//! 画廊在应用里的落脚处：开关、版面、画什么、键盘与指针。
//!
//! 画廊把整个窗口排成一面缩略图墙（版面与绘制见 [`crate::ui::gallery`]），盖在画面上面：
//! 开着时画面、工具栏、缩略图条都不画，选中的那一格（键盘的游标）与滚动的位置是它自己的状态，
//! 不动当前打开的那一张。方向键、翻页键、Home 与 End 挪选中的格子，回车或点一下打开它，
//! Esc 回到看图。窗口小了会先撑大到工作区的八成（见 [`target_size`]），关掉时缩回原样，
//! 窗口里的画面也回到原来的位置。
//! 缩略图与缩略图条用同一套后台生成和缓存（见 [`super::thumbhub`]），只是边长不同。

use std::collections::{BTreeSet, HashSet};
use std::ops::{Range, RangeInclusive};
use std::sync::Arc;
use std::time::{Duration, Instant};

use pikna_raster::Filter;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, NamedKey};
use winit::window::CursorIcon;

use super::strip::{badge_text, face_of, side_px};
use super::tools::room::{self, Grown, Placement};
use super::{App, Drag, DONE_FLASH};
use crate::config::{DEFAULT_GALLERY_NAMES, DEFAULT_GALLERY_SIZE, GALLERY_SIZE};
use crate::i18n::tr_fmt;
use crate::keymap::{Button, DragRole, Mods, Trigger, Wheel};
use crate::platform;
use crate::platform::clock::local_civil;
use crate::source::{human_size, Source};
use crate::thumbs::{About, Slot};
use crate::ui::gallery::{edge_scroll, step, Cell, Footer, Grid, Lay, Move};
use crate::ui::overlay::Tone;
use crate::ui::strip::Face;
use crate::ui::toolbar::Action;
use crate::view::{Rect, View};

/// 画廊想要的窗口大小占工作区的比例（宽与高各自）。
const WANT: f64 = 0.8;

/// 缩略图的边长：滚轮每滚一格（或按一下“放大”“缩小”）变这么多像素。
const SIZE_STEP: f64 = 16.0;

/// 框选拖到边缘时自动滚动的一拍。
const BAND_TICK: Duration = Duration::from_millis(40);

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

/// 框选进行中的状态：起点锚在内容上（跟着滚动走），终点跟着指针（在屏幕上不动）。
/// 并入还是替换、作为底子的选区，都以起手那一刻为准，拖动途中换修饰键不算数。
#[derive(Clone, Debug)]
pub(super) struct Band {
    /// 起手那点（内容坐标：y 加着那一刻的滚动量）。
    pub start: (i64, i64),
    /// 指针此刻那点（窗口坐标；算命中时再加上此刻的滚动量）。
    pub now: (i64, i64),
    /// 真=并入起手时的选区（Ctrl 起手），假=替换。
    pub union: bool,
    /// 起手那一刻选区里的文件（并入的底数、取消时还原的，都凭文件不凭死下标）。
    pub base: HashSet<Source>,
}

/// 画廊开着时的状态。
pub(super) struct Gallery {
    /// 游标所在的那一格（`list.sources()` 里的位置），以及它是哪个文件：
    /// 列表重排、增减之后凭文件把游标找回来。游标不一定在选区里（Ctrl+点击能把它点出去）。
    sel: usize,
    sel_src: Option<Source>,
    /// 扩选的锚点与它是哪个文件：Shift+点击、Shift+移动从它数到游标；
    /// 普通移动、普通点击、Ctrl+点击与 Ctrl+移动让它跟着游标，Shift+扩选不动它。
    anchor: usize,
    anchor_src: Option<Source>,
    /// 选中的格子（下标，画格子用）与它们是哪些文件（列表重排、增减之后凭文件找回来）：
    /// 两份一起写、不分家（见 [`Gallery::mark`]）。可以为空（Ctrl+点击把最后一格也点掉）。
    marks: BTreeSet<usize>,
    marks_src: HashSet<Source>,
    /// 滚动量（内容里比窗口最上面高出多少像素）。
    top: i64,
    follow: Follow,
    /// 指针停在哪一格上（上一次算的）。
    hover: Option<usize>,
    /// 左键刚按在哪一格上：松开时指针还在那一格上才算点击。
    held: Option<usize>,
    /// 框选进行中（见 [`Band`]）。
    band: Option<Band>,
    /// 为放下画廊撑大过窗口：关掉时缩回。
    grown: Option<Grown>,
    /// 打开时画面的位置：窗口撑大又缩回之后，画面不该跟着挪。
    view: View,
    /// 打开时窗口里摆着的是哪一张（`App` 的 `shown`）：关掉时画面上换成了别的（开着时删掉了眼前这张），
    /// 窗口就不缩回原样，而是按现在这张重排（见 [`App::close_gallery`]）。
    opened_on: Option<Source>,
    /// 调缩略图大小时还没攒够一像素的零头（触摸板一次只滚一点点），见 [`resized`]。
    carry: f64,
}

impl Gallery {
    fn new(
        sel: usize,
        src: Option<Source>,
        opened_on: Option<Source>,
        grown: Option<Grown>,
        view: View,
    ) -> Self {
        Self {
            sel,
            sel_src: src.clone(),
            anchor: sel,
            anchor_src: src.clone(),
            marks: BTreeSet::from([sel]),
            marks_src: src.into_iter().collect(),
            top: 0,
            follow: Follow::Center,
            hover: None,
            held: None,
            band: None,
            grown,
            view,
            opened_on,
            carry: 0.0,
        }
    }

    /// 游标挪到第 `i` 格（`src` 是它的文件），选区不动：下次重绘时滚到看得见。
    fn move_cursor(&mut self, i: usize, src: Option<Source>) {
        self.sel = i;
        self.sel_src = src;
        self.follow = Follow::Reveal;
    }

    /// 选中集合整个换掉（`indices` 是列表里的位置）：下标与文件两份一起写，不分家；
    /// 越界的下标丢弃。
    fn mark(&mut self, sources: &[Source], indices: impl IntoIterator<Item = usize>) {
        let marks: BTreeSet<usize> = indices.into_iter().filter(|&i| i < sources.len()).collect();
        self.marks_src = marks.iter().map(|&i| sources[i].clone()).collect();
        self.marks = marks;
    }

    /// 游标与锚点都落在第 `i` 格（普通点击、普通移动、Ctrl+移动之后的位置就是新的起点）。
    fn land(&mut self, i: usize, sources: &[Source]) {
        self.move_cursor(i, sources.get(i).cloned());
        self.anchor = i;
        self.anchor_src = sources.get(i).cloned();
    }

    /// 只选第 `i` 格（普通点击、普通移动）：选区塌缩成它，游标、锚点都落在它上面。
    fn collapse_to(&mut self, i: usize, sources: &[Source]) {
        self.mark(sources, [i]);
        self.land(i, sources);
    }

    /// 切换第 `i` 格（Ctrl+点击、Ctrl+空格）：选中的取消，没选的补上；游标、锚点落在它上面。
    /// 最后一格也能点掉：选区可以是空的。
    fn toggle(&mut self, i: usize, sources: &[Source]) {
        let mut marks = self.marks.clone();
        if !marks.remove(&i) {
            marks.insert(i);
        }
        self.mark(sources, marks);
        self.land(i, sources);
    }

    /// 从锚点扩到第 `i` 格（Shift+点击、Shift+移动）：选区换成锚点到它的整段，锚点不动。
    fn extend_to(&mut self, i: usize, sources: &[Source]) {
        let marks: Vec<usize> = span(self.anchor, i).collect();
        self.mark(sources, marks);
        self.move_cursor(i, sources.get(i).cloned());
    }

    /// 锚点到第 `i` 格的整段并入现有选区（Ctrl+Shift+点击、Ctrl+Shift+移动），锚点不动。
    fn union_extend_to(&mut self, i: usize, sources: &[Source]) {
        let mut marks = self.marks.clone();
        marks.extend(span(self.anchor, i));
        self.mark(sources, marks);
        self.move_cursor(i, sources.get(i).cloned());
    }

    /// 全选（Ctrl+A）：游标、锚点不动。
    fn select_all(&mut self, sources: &[Source]) {
        self.mark(sources, 0..sources.len());
    }

    /// 列表变了（重排、增减）：选中集合、游标与锚点凭文件找回来，没了的从选区去掉；
    /// 锚点的文件没了退到游标。`count` 至少是 1。返回重排后的游标位置。
    fn resync(&mut self, sources: &[Source]) -> usize {
        let count = sources.len();
        let mut marks = BTreeSet::new();
        let mut kept = HashSet::new();
        let mut cursor_at = None;
        let mut anchor_at = None;
        for (i, src) in sources.iter().enumerate() {
            if self.marks_src.contains(src) {
                marks.insert(i);
                kept.insert(src.clone());
            }
            if Some(src) == self.sel_src.as_ref() {
                cursor_at = Some(i);
            }
            if Some(src) == self.anchor_src.as_ref() {
                anchor_at = Some(i);
            }
        }
        self.marks = marks;
        self.marks_src = kept;
        let sel = resynced(cursor_at, self.sel, count);
        // 游标没落着文件（位置顶替）：落点的文件就是它现在记着的
        self.move_cursor(sel, sources.get(sel).cloned());
        match anchor_at {
            Some(i) => {
                self.anchor = i;
            }
            None => {
                self.anchor = sel;
                self.anchor_src = self.sel_src.clone();
            }
        }
        sel
    }

    /// 滚到 `top`（滚轮滚的）：选中的那一格不再把它拉回去。
    fn scroll_to(&mut self, top: i64) {
        self.top = top;
        self.follow = Follow::Stay;
    }

    /// 记着的文件改了名（`renamed` 把一个来源映到改名后的样子，这批里没有它是 `None`）：
    /// 游标、锚点与选区里的每一个都跟着到新名字，改名的文件不该从选区里掉出去。
    /// 选区里的格子下标，按下标顺序（并排对比的入口读它）。
    pub(super) fn marks(&self) -> Vec<usize> {
        self.marks.iter().copied().collect()
    }

    /// 选区里的格数（启用“并排对比”只要这个数，不排下标）。
    pub(super) fn marks_len(&self) -> usize {
        self.marks.len()
    }

    pub(super) fn rename_followed(&mut self, renamed: impl Fn(&Source) -> Option<Source>) {
        if let Some(new) = self.sel_src.as_ref().and_then(&renamed) {
            self.sel_src = Some(new);
        }
        if let Some(new) = self.anchor_src.as_ref().and_then(&renamed) {
            self.anchor_src = Some(new);
        }
        self.marks_src = self
            .marks_src
            .drain()
            .map(|src| renamed(&src).unwrap_or(src))
            .collect();
    }

    /// 框选起手：`union` 是 Ctrl 起手（并入），否则替换。底子按此刻的选区记。
    fn band_begin(&mut self, union: bool, sources: &[Source]) {
        self.band = Some(Band {
            start: (0, 0),
            now: (0, 0),
            union,
            base: self
                .marks
                .iter()
                .filter_map(|&i| sources.get(i))
                .cloned()
                .collect(),
        });
    }

    /// 框碰到了这些格子（`hit`，下标）：替换就全是它们，并入就加上起手时的底子。
    fn band_apply(&mut self, hit: Vec<usize>, sources: &[Source]) {
        let Some(band) = &self.band else {
            return;
        };
        let marks: BTreeSet<usize> = if band.union {
            sources
                .iter()
                .enumerate()
                .filter(|(_, src)| band.base.contains(src))
                .map(|(i, _)| i)
                .chain(hit)
                .collect()
        } else {
            hit.into_iter().collect()
        };
        self.mark(sources, marks);
    }

    /// 框选取消（Esc）：回到起手那一刻的选区。
    fn band_cancel(&mut self, sources: &[Source]) {
        let Some(band) = self.band.take() else {
            return;
        };
        let kept: Vec<usize> = sources
            .iter()
            .enumerate()
            .filter(|(_, src)| band.base.contains(src))
            .map(|(i, _)| i)
            .collect();
        self.mark(sources, kept);
    }

    /// 框选松手：选区非空时游标与锚点落在最靠前的一格，空了就呆在原地。
    /// 落位不该拖着墙走：框选是鼠标的手势，自动滚动滚到深处松手，墙留在原地（跟滚轮一样），
    /// 游标就算露在外面，等下次用键盘挪了再滚回去不迟。
    fn band_end(&mut self, sources: &[Source]) {
        self.band = None;
        if let Some(&first) = self.marks.iter().next() {
            self.land(first, sources);
            self.follow = Follow::Stay;
        }
    }
}

/// 重绘前备好的东西：借了画布之后就只管画。
pub(super) struct Paint {
    pub lay: Lay,
    pub cells: Vec<Cell>,
    pub footer: Footer,
    /// 框选中的框（窗口坐标 x, y, w, h，裁进排缩略图的那一块）：没有在框选是 `None`。
    pub band: Option<(i32, i32, usize, usize)>,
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

/// 阅读顺序里 `a` 到 `b` 的整段（含两头，不分方向）。
fn span(a: usize, b: usize) -> RangeInclusive<usize> {
    if a <= b {
        a..=b
    } else {
        b..=a
    }
}

/// 列表变了之后游标该落在哪：原来的文件还在（`found` 是它现在的位置）就跟着它走；
/// 没了（被删、被改名）就落在原来那个位置上（现在顶替它的那一张），不越过末尾。`count` 至少是 1。
fn resynced(found: Option<usize>, old: usize, count: usize) -> usize {
    found.unwrap_or_else(|| old.min(count.saturating_sub(1)))
}

/// 底栏上的字：左边是游标那张的名字，后面淡淡地跟着它的详情（见 [`detail_of`]），
/// 右边是第几张与操作提示；选中的不止一格时最前面再加上“选中 N 项”。
fn footer(name: String, detail: String, sel: usize, count: usize, marked: usize) -> Footer {
    let mut right = String::new();
    if marked > 1 {
        right.push_str(&tr_fmt!("选中 {n} 项", n = marked));
        right.push_str("   ");
    }
    right.push_str(&tr_fmt!("{} / {}   Enter 打开   Esc 返回", sel + 1, count));
    Footer {
        left: name,
        detail,
        right,
    }
}

/// 选中那张的详情：原图的像素尺寸、文件大小与修改时间（本地时间，精确到分），用 “ · ” 隔开。
/// 尺寸是缩略图做好时才记下的，没做好（或做不出来）就什么也不写；
/// 大小与时间只有磁盘上的文件才有——压缩包里的条目取到的是压缩包本身的，不是它的，不写。
fn detail_of(src: &Source, about: Option<About>) -> String {
    let Some(about) = about else {
        return String::new();
    };
    let mut parts = vec![format!("{}×{}", about.from.0, about.from.1)];
    if let (Source::File(_), Some((modified, len))) = (src, about.stamp) {
        parts.push(human_size(len));
        if let Some(civil) = local_civil(modified) {
            parts.push(civil.to_minute());
        }
    }
    parts.join(" · ")
}

/// 画廊里拖动按下的键做什么：挪窗口；全屏时窗口动不了，也没有画面可滚，什么也不做。
pub(super) fn drag_role(fullscreen: bool) -> DragRole {
    if fullscreen {
        DragRole::Nothing
    } else {
        DragRole::MoveWindow
    }
}

/// 缩略图边长 `size` 滚了 `steps` 格（正是放大，负是缩小）之后是多少，夹在设置允许的范围里
/// （`ui.gallery_size`）。`carry` 是前几次没用掉的零头：触摸板一次只滚一点点，攒够一像素才变，
/// 不然小幅的滚动都被取整吃掉了。返回（新的边长，新的零头）；顶到头就不攒了（再滚也过不去）。
fn resized(size: u32, carry: f64, steps: f64) -> (u32, f64) {
    let want = carry + steps * SIZE_STEP;
    // 离谱的滚动量（无穷、非数）当没滚，零头也别带坏
    let want = if want.is_finite() { want } else { 0.0 };
    let whole = want.trunc() as i64;
    let free = i64::from(size).saturating_add(whole);
    let to = free.clamp(*GALLERY_SIZE.start(), *GALLERY_SIZE.end());
    (to as u32, if to == free { want.fract() } else { 0.0 })
}

/// 滚轮这一下是不是调缩略图的大小：按着修饰键（`held`）、而且这样的滚轮绑给了“放大”或“缩小”（`bound`）才是，
/// 返回调几格（放大为正；用绑的命令定正负，不看滚的方向——改绑成“往上滚是缩小”也跟着走）。
/// 不带修饰键的滚轮是滚墙，不管它绑了什么。
fn zoom_of_wheel(held: Mods, bound: Option<Action>, steps: f64) -> Option<f64> {
    if held == Mods::NONE {
        return None;
    }
    match bound {
        Some(Action::ZoomIn) => Some(steps.abs()),
        Some(Action::ZoomOut) => Some(-steps.abs()),
        _ => None,
    }
}

/// 应用配置时缩略图的大小用哪个：配置里的值变了（`config_now` 不同于上一次的 `config_before`）就用新的；
/// 没变，就沿用现在的 `session`（可能是在画廊里临时调过的），不让无关的设置改动把它冲回去。
fn adopted_size(config_now: u32, config_before: u32, session: u32) -> u32 {
    if config_now == config_before {
        session
    } else {
        config_now
    }
}

/// 缩略图已经顶到头、还往那个方向调时该说的话（没顶到头是 `None`）。
fn at_limit(size: u32, steps: f64) -> Option<String> {
    let (min, max) = (*GALLERY_SIZE.start(), *GALLERY_SIZE.end());
    let size = i64::from(size);
    if steps > 0.0 && size >= max {
        Some(tr_fmt!("缩略图已经最大了（{max} 像素）", max = max))
    } else if steps < 0.0 && size <= min {
        Some(tr_fmt!("缩略图已经最小了（{min} 像素）", min = min))
    } else {
        None
    }
}

/// 调缩略图大小时让哪一张留在原处：指针下的；指针不在格子上就是选中的那一张（它得看得见）；
/// 再不然是最上面看得见的那一张（`seen` 是看得见的那些）。一张也没有是 `None`。
fn anchor_for(under: Option<usize>, sel: usize, seen: &Range<usize>) -> Option<usize> {
    under
        .or_else(|| seen.contains(&sel).then_some(sel))
        .or_else(|| (!seen.is_empty()).then_some(seen.start))
}

/// 新大小的缩略图还没做好时拿别的大小的顶一下（`other` 是它按多大的边长做的）：缩放到最长边 `side`，
/// 做好了就被换掉。图本来就比做它时的边长小的（没缩过），顶多放到它自己的大小，不放大到比真的还大。
/// 没得顶（或者别的大小也没做成）就还是“正在做”。
fn stand_in(other: Option<(usize, &Slot)>, side: usize) -> Face {
    let Some((made_for, Slot::Ready(bmp))) = other else {
        return Face::Pending;
    };
    let long = bmp.w.max(bmp.h);
    if long == 0 {
        return Face::Pending;
    }
    let side = side.max(1);
    let want = if long < made_for {
        side.min(long)
    } else {
        side
    };
    if want == long {
        return Face::Ready(Arc::clone(bmp));
    }
    let scale = want as f64 / long as f64;
    let fit = |len: usize| ((len as f64 * scale).round() as usize).clamp(1, want);
    Face::Ready(Arc::new(bmp.resized(
        fit(bmp.w),
        fit(bmp.h),
        Filter::Bilinear,
    )))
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
        self.gallery = Some(Gallery::new(sel, src, self.shown.clone(), grown, self.view));
        // 工具栏盖不到画廊上：要是正弹着，让它照常收起
        self.chrome.on_leave(Instant::now());
        self.request_redraw();
    }

    /// 关掉画廊：窗口撑大过就缩回去，画面回到原来的位置。真关了一个返回 `true`。
    /// 开着时眼前那张换了（删掉了它，或者开画廊时它还没载完）：窗口与画面都是按旧的那张摆的，
    /// 缩回去、放回去都不对，改按现在这张重排（画廊开着时窗口归它管，见 [`App::relayout`]）。
    pub(super) fn close_gallery(&mut self) -> bool {
        let Some(gallery) = self.gallery.take() else {
            return false;
        };
        // 缩略图条（要是开着）接着自己的名单去做
        self.thumbs.stop();
        if self.shown != gallery.opened_on {
            self.relayout();
        } else if let (Some(grown), Some(win), false) =
            (gallery.grown, &self.window, self.fullscreen)
        {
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

    /// 文件类命令（删除、属性、复制路径、复制或剪切文件、在文件管理器里显示）对着列表里的哪一项：
    /// 画廊开着是选中的那一格（它摆在眼前、带着亮框，底栏写着它的名字），否则是当前这一张。
    /// 列表空了（没有这一项）是 `None`。
    pub(super) fn target_at(&self) -> Option<usize> {
        let at = self
            .gallery
            .as_ref()
            .map_or_else(|| self.list.position(), |gallery| gallery.sel);
        (at < self.list.len()).then_some(at)
    }

    /// [`App::target_at`] 那一项。
    pub(super) fn file_target(&self) -> Option<&Source> {
        self.list.sources().get(self.target_at()?)
    }

    /// 文件操作（删除、复制、剪切、复制路径、改名）对着哪些下标，按下标顺序：
    /// 画廊开着是选区里的每一格（选区可以是空的——Ctrl+点掉了最后一格），没开是当前位置那一项。
    /// 属性、在文件管理器里显示这些仍只对一格的，走 [`App::file_target`]，不经这里。
    pub(super) fn target_indices(&self) -> Vec<usize> {
        match self.gallery.as_ref() {
            Some(gallery) => gallery.marks.iter().copied().collect(),
            None => self.target_at().into_iter().collect(),
        }
    }

    /// 主修饰键（Windows、Linux 是 Ctrl，macOS 是 Cmd）与 Shift 现在按没按着。
    pub(super) fn selection_mods(&self) -> (bool, bool) {
        let primary = if cfg!(target_os = "macos") {
            self.mods.super_key()
        } else {
            self.mods.control_key()
        };
        (primary, self.mods.shift_key())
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
        let marked_count = self.gallery.as_ref().map_or(1, |g| g.marks.len());
        let cells = grid
            .visible()
            .map(|i| {
                let src = &sources[i];
                Cell {
                    at: grid.pos(i),
                    // 这个大小的还没做好（刚调过大小）：先拿别的大小的顶着，不让墙一下子空掉
                    face: match self.thumbs.peek(src, side) {
                        Some(slot) => face_of(Some(slot)),
                        None => stand_in(self.thumbs.nearest(src, side), side),
                    },
                    name: names.then(|| src.base_name()),
                    marked: self.gallery.as_ref().is_some_and(|g| g.marks.contains(&i)),
                    cursor: i == sel,
                    hover: hover == Some(i),
                    badge: badge_text(&self.thumbs, src),
                }
            })
            .collect();
        let name = sources.get(sel).map(Source::label).unwrap_or_default();
        let detail = sources
            .get(sel)
            .map(|src| detail_of(src, self.thumbs.about(src)))
            .unwrap_or_default();
        let band = self
            .gallery
            .as_ref()
            .and_then(|g| g.band.as_ref())
            .and_then(|band| {
                // 起点在内容坐标（换成窗口的），终点本来就在窗口坐标；竖直方向裁进排缩略图的那一块，
                // 框不盖到底栏上
                let (x0, x1) = (band.start.0.min(band.now.0), band.start.0.max(band.now.0));
                let sy = band.start.1 - grid.top;
                let (y0, y1) = (sy.min(band.now.1), sy.max(band.now.1));
                let (y0, y1) = (
                    y0.clamp(0, i64::from(grid.view_h)),
                    y1.clamp(0, i64::from(grid.view_h)),
                );
                let (w, h) = (x1 - x0, y1 - y0);
                (w > 0 && h > 0).then(|| {
                    (
                        x0.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
                        y0 as i32,
                        w.min(i64::from(u32::MAX)) as usize,
                        h as usize,
                    )
                })
            });
        Some(Paint {
            lay: grid.lay,
            cells,
            footer: footer(name, detail, sel, grid.count, marked_count),
            band,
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
        // Alt 与非主修饰键的平台键（Win、macOS 的 Ctrl）：让位给快捷键与系统
        if self.mods.alt_key() {
            return false;
        }
        let (primary, shift) = self.selection_mods();
        let other_meta = if cfg!(target_os = "macos") {
            self.mods.control_key()
        } else {
            self.mods.super_key()
        };
        if other_meta {
            return false;
        }
        if matches!(key, Key::Named(NamedKey::Enter)) && !primary && !shift {
            self.open_from_gallery(el, sel);
            return true;
        }
        // Ctrl+空格（macOS 是 Cmd+空格）：切换游标所在格
        if matches!(key, Key::Named(NamedKey::Space)) && primary && !shift {
            let sources = self.list.sources();
            if let Some(gallery) = self.gallery.as_mut() {
                gallery.toggle(sel, sources);
            }
            self.request_redraw();
            return true;
        }
        let Some(mv) = move_of(key) else {
            return false;
        };
        if let Some(grid) = self.gallery_grid() {
            let to = step(grid.count, grid.cols, grid.page_rows(), sel, mv);
            let sources = self.list.sources();
            if let Some(gallery) = self.gallery.as_mut() {
                match (primary, shift) {
                    // 普通移动：游标走、锚点跟，选区塌缩成只剩游标
                    (false, false) => gallery.collapse_to(to, sources),
                    // Shift+移动：从锚点扩到落点，选区换成这一段
                    (false, true) => gallery.extend_to(to, sources),
                    // Ctrl+移动：只走游标，选区不动（落点就是新的锚点）
                    (true, false) => {
                        gallery.move_cursor(to, sources.get(to).cloned());
                        gallery.anchor = to;
                        gallery.anchor_src = sources.get(to).cloned();
                    }
                    // Ctrl+Shift+移动：这一段并入现有选区
                    (true, true) => gallery.union_extend_to(to, sources),
                }
            }
            self.request_redraw();
        }
        true
    }

    /// 滚轮：把整面墙往上或往下滚；带着修饰键、又绑给“放大”“缩小”的滚轮（默认是 Ctrl+滚轮）改缩略图的大小，
    /// 不滚墙。返回真表示这一下归画廊了（开着时画面是看不见的，不该缩放它）。
    pub(super) fn gallery_wheel(&mut self, steps: f64) -> bool {
        if self.gallery.is_none() {
            return false;
        }
        let held = self.held();
        let dir = if steps > 0.0 { Wheel::Up } else { Wheel::Down };
        let bound = self.keymap.get(&Trigger::Wheel(dir, held));
        if let Some(zoom) = zoom_of_wheel(held, bound, steps) {
            self.gallery_zoom(zoom);
            return true;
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

    /// 缩略图变大（`steps` 为正）或变小：一格 [`SIZE_STEP`] 像素，夹在设置允许的范围里。
    /// 只管这一次开着的程序，常用的大小在设置里定（`ui.gallery_size`）。指针下的那一张
    /// （见 [`anchor_for`]）尽量留在原来的高度上，不被整面墙带跑；缩略图按新的大小重做，
    /// 做好之前先拿旧的缩放着顶（见 [`stand_in`]）。
    pub(super) fn gallery_zoom(&mut self, steps: f64) {
        let Some(carry) = self.gallery.as_ref().map(|g| g.carry) else {
            return;
        };
        let was = self.gallery_prefs.size;
        let (size, carry) = resized(was, carry, steps);
        if let Some(gallery) = self.gallery.as_mut() {
            gallery.carry = carry;
        }
        if size == was {
            // 小幅的滚动还没攒够一像素不用吭声；已经顶到头了就说一声
            if let Some(edge) = at_limit(was, steps) {
                self.flash(edge, Tone::Normal, Some(DONE_FLASH));
            }
            return;
        }
        // 先在旧的排法里看哪一张该留在原处、它现在在窗口里多高
        let anchor = self.gallery_grid().and_then(|grid| {
            let cursor = (self.cursor.0.floor() as i32, self.cursor.1.floor() as i32);
            let under = if self.inside { grid.hit(cursor) } else { None };
            let sel = self.gallery.as_ref().map_or(0, |g| g.sel);
            anchor_for(under, sel, &grid.visible()).map(|i| (i, grid.pos(i).1))
        });
        self.gallery_prefs.size = size;
        if let Some((i, y)) = anchor {
            let top = self.gallery_grid_at(0).anchored(i, y);
            if let Some(gallery) = self.gallery.as_mut() {
                gallery.scroll_to(top);
            }
        }
        self.flash(
            tr_fmt!("缩略图 {size} 像素", size = size),
            Tone::Normal,
            Some(DONE_FLASH),
        );
        self.request_redraw();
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

    /// 左键按下：按着修饰键摆弄选区（Ctrl 切换、Shift 扩、Ctrl+Shift 并入，都不构成点击，松开不打开）；
    /// 普通按下选中那一格、选区塌缩成它，松开时还在那一格上才算点击（打开它）；
    /// 点在墙上空白处塌缩到只剩游标（底栏不是墙：它是拖窗口的把手）。拖出阈值就是框选
    /// （在墙上）或挪窗口（在底栏上），见 [`App::gallery_band_begin`] 与 [`drag_role`]。
    pub(super) fn gallery_pressed(&mut self) {
        let cell = self.gallery_cell_at(self.cursor);
        let footer = self.gallery_in_footer(self.cursor);
        let (primary, shift) = self.selection_mods();
        let mut openable = false;
        {
            let sources = self.list.sources();
            if let Some(gallery) = self.gallery.as_mut() {
                match (cell, primary, shift) {
                    (Some(i), false, false) => {
                        gallery.collapse_to(i, sources);
                        openable = true;
                    }
                    (Some(i), true, false) => gallery.toggle(i, sources),
                    (Some(i), false, true) => gallery.extend_to(i, sources),
                    (Some(i), true, true) => gallery.union_extend_to(i, sources),
                    (None, false, false) if !footer => {
                        // 墙上的空白处：塌缩到只剩游标，游标不动（底栏是拖窗口的把手，不算墙）
                        let sel = gallery.sel;
                        gallery.mark(sources, [sel]);
                    }
                    (None, _, _) => {}
                }
                gallery.held = if openable { cell } else { None };
            }
        }
        self.request_redraw();
        self.drag = Drag::Pending {
            button: Button::Left,
            start: self.cursor,
        };
    }

    /// 右键点某一格：游标先挪到它，再弹菜单——菜单“文件”里的“删除”“属性”……对着的是它，
    /// 不能是点之前选着的另一格。它已经在选区里时选区不塌缩（菜单对的是整个选区）；
    /// 在选区外就先塌缩成只选它。点在空白处什么也不动。
    pub(super) fn gallery_right_clicked(&mut self) {
        let Some(i) = self.gallery_cell_at(self.cursor) else {
            return;
        };
        let sources = self.list.sources();
        if let Some(gallery) = self.gallery.as_mut() {
            if gallery.marks.contains(&i) {
                gallery.move_cursor(i, sources.get(i).cloned());
            } else {
                gallery.collapse_to(i, sources);
            }
        }
        self.request_redraw();
    }

    /// 按着的键拖出了阈值：这一下不是点击了。
    pub(super) fn gallery_dragged(&mut self) {
        if let Some(gallery) = self.gallery.as_mut() {
            gallery.held = None;
        }
    }

    /// 这一点（窗口坐标）在不在底栏上：底栏是拖窗口的把手，不是墙。
    pub(super) fn gallery_in_footer(&mut self, p: (f64, f64)) -> bool {
        let Some(grid) = self.gallery_grid() else {
            return false;
        };
        p.1 >= f64::from(grid.view_h)
    }

    /// 框选起手：`start` 是按下的位置、`pos` 是此刻指针的位置（都是窗口坐标）。
    /// Ctrl（macOS 是 Cmd）起手是并入，否则替换；修饰键以这一下为准，拖动途中不重新读。
    pub(super) fn gallery_band_begin(&mut self, start: (f64, f64), pos: (f64, f64)) {
        let Some(grid) = self.gallery_grid() else {
            return;
        };
        let (union, _) = self.selection_mods();
        let sources = self.list.sources();
        if let Some(gallery) = self.gallery.as_mut() {
            gallery.band_begin(union, sources);
            if let Some(band) = gallery.band.as_mut() {
                band.start = (start.0 as i64, start.1 as i64 + grid.top);
                band.now = (pos.0 as i64, pos.1 as i64);
            }
        }
        self.drag = Drag::Banding {
            button: Button::Left,
        };
        self.gallery_band_apply(grid);
        self.request_redraw();
    }

    /// 拖着框时指针移动：终点跟着走，碰到哪些格子重算。
    pub(super) fn gallery_band_moved(&mut self, pos: (f64, f64)) {
        let Some(grid) = self.gallery_grid() else {
            return;
        };
        if let Some(gallery) = self.gallery.as_mut() {
            if let Some(band) = gallery.band.as_mut() {
                band.now = (pos.0 as i64, pos.1 as i64);
            }
        }
        self.gallery_band_apply(grid);
        self.request_redraw();
    }

    /// 按框现在的样子重算命中并应用（起点在内容坐标、终点是窗口坐标加此刻的滚动量）。
    fn gallery_band_apply(&mut self, grid: Grid) {
        let Some(rect) = self
            .gallery
            .as_ref()
            .and_then(|g| g.band.as_ref())
            .map(|band| {
                (
                    band.start.0,
                    band.start.1,
                    band.now.0,
                    band.now.1 + grid.top,
                )
            })
        else {
            return;
        };
        let hit = grid.cells_in(rect);
        let sources = self.list.sources();
        if let Some(gallery) = self.gallery.as_mut() {
            gallery.band_apply(hit, sources);
        }
    }

    /// 框选松手：选区非空时游标落在最靠前的一格。
    pub(super) fn gallery_band_end(&mut self) {
        let sources = self.list.sources();
        if let Some(gallery) = self.gallery.as_mut() {
            gallery.band_end(sources);
        }
        self.band_autoscroll_at = None;
        self.request_redraw();
    }

    /// `Esc`：放下拖到一半的框，选区回到起手那一刻。真有框才返回真。
    pub(super) fn cancel_gallery_band(&mut self) -> bool {
        if !self.gallery.as_ref().is_some_and(|g| g.band.is_some()) {
            return false;
        }
        let sources = self.list.sources();
        if let Some(gallery) = self.gallery.as_mut() {
            gallery.band_cancel(sources);
        }
        self.drag = Drag::Idle;
        self.band_autoscroll_at = None;
        self.request_redraw();
        true
    }

    /// 框选的自动滚动（[`BAND_TICK`] 一拍）：指针在排缩略图那一块的上下沿里，墙就往那边滚，
    /// 越深越快；滚完按新的滚动量重算命中（指针没动，终点在内容坐标里跟着墙走）。
    pub(super) fn tick_band_autoscroll(&mut self, now: Instant) {
        if !matches!(self.drag, Drag::Banding { .. }) || self.gallery.is_none() {
            self.band_autoscroll_at = None;
            return;
        }
        let due = *self.band_autoscroll_at.get_or_insert(now + BAND_TICK);
        if now < due {
            return;
        }
        self.band_autoscroll_at = Some(now + BAND_TICK);
        let Some(grid) = self.gallery_grid() else {
            return;
        };
        let zone = i64::from(grid.lay.row_pitch());
        let by = edge_scroll(self.cursor.1 as i64, i64::from(grid.view_h), zone);
        if by == 0 {
            return;
        }
        let top = grid.scrolled(by);
        if top == grid.top {
            return;
        }
        let grid = self.gallery_grid_at(top);
        if let Some(gallery) = self.gallery.as_mut() {
            gallery.top = top;
            gallery.follow = Follow::Stay;
        }
        self.gallery_band_apply(grid);
        self.request_redraw();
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
        if self.gallery.is_none() {
            return;
        }
        let count = self.list.len();
        if count == 0 {
            self.close_gallery();
            return;
        }
        let sources = self.list.sources();
        if let Some(gallery) = self.gallery.as_mut() {
            gallery.resync(sources);
        }
        self.request_redraw();
    }

    /// 配置里的画廊选项（`prefs`，每次应用配置都会送来）：版面按新的重排。
    /// 缩略图的大小只在配置里的值变了才去改：画廊里临时调的大小（Ctrl+滚轮），
    /// 不该被无关的设置改动冲掉（同缩略图条的开关）。
    pub(super) fn set_gallery_prefs(&mut self, prefs: Prefs) {
        let size = adopted_size(
            prefs.size,
            self.gallery_config.size,
            self.gallery_prefs.size,
        );
        self.gallery_config = prefs;
        let now = Prefs {
            size,
            names: prefs.names,
        };
        if now == self.gallery_prefs {
            return;
        }
        self.gallery_prefs = now;
        self.gallery_resized();
        self.request_redraw();
    }

    /// 全选（Ctrl+A）：画廊开着才轮到它（命令的可用与否已经管过）。
    pub(super) fn gallery_select_all(&mut self) {
        let sources = self.list.sources();
        if let Some(gallery) = self.gallery.as_mut() {
            gallery.select_all(sources);
        }
        self.request_redraw();
    }

    /// 命令行上的 `--gallery`：一开始就开画廊。开不了的（粘贴来的图、编辑视图里、放着幻灯片……）
    /// 说明原因，不闷声不响；已经开着的就不动。
    fn start_gallery(&mut self) {
        if self.gallery.is_some() {
            return;
        }
        if self.toolbar_look().enabled(Action::Gallery) {
            self.open_gallery();
        } else {
            self.explain_disabled(Action::Gallery);
        }
    }

    /// 起始参数里有 `--gallery`（见 [`App::apply_start`]）：图都准备好了就开；第一张图还在载入就记下来，
    /// 等它显示出来（或打不开）再开（见 [`App::open_gallery_when_ready`]），不然它一到，
    /// 窗口就缩成它的大小，把撑大了的画廊压回去。
    pub(super) fn open_gallery_at_start(&mut self) {
        if self.wanted.is_some() {
            self.gallery_when_ready = true;
        } else {
            self.start_gallery();
        }
    }

    /// 等的那张图显示出来了（或打不开了）：要是命令行要求一开始就开画廊，现在开。
    pub(super) fn open_gallery_when_ready(&mut self) {
        if std::mem::take(&mut self.gallery_when_ready) {
            self.start_gallery();
        }
    }
}

#[cfg(test)]
mod tests;

impl App {
    /// What the accessibility tree says about the gallery: the same viewport
    /// window the paint loop uses, so the tree never claims a cell that is not
    /// on screen. `None` when the wall is not visible at all — closed, or
    /// covered by the side-by-side comparison (the paint path's own rule).
    /// Needs `&mut` for the font metrics the grid math goes through; the
    /// measurement caches, nothing semantic changes.
    pub(super) fn gallery_a11y_snap(&mut self) -> Option<crate::a11y::GallerySnap> {
        self.gallery.as_ref()?;
        if self.sideby.is_some() {
            return None;
        }
        let grid = self.gallery_grid()?;
        let gallery = self.gallery.as_ref()?;
        let sources = self.list.sources();
        let count = sources.len();
        let cols = grid.cols.max(1);
        let cells = grid
            .visible()
            .filter_map(|i| {
                let src = sources.get(i)?;
                let (x, y) = grid.pos(i);
                Some(crate::a11y::GalleryCellSnap {
                    index: i,
                    // The tree always names, even with names off in the
                    // settings — a screen reader cannot see the thumbnail.
                    name: src.base_name(),
                    rect: (x, y, grid.lay.cell, grid.lay.row()),
                    cursor: i == gallery.sel,
                    col: i % cols,
                    row: i / cols,
                })
            })
            .collect();
        let sel = gallery.sel;
        let name = sources.get(sel).map(Source::label).unwrap_or_default();
        let detail = sources
            .get(sel)
            .map(|src| detail_of(src, self.thumbs.about(src)))
            .unwrap_or_default();
        let foot = footer(name, detail, sel, count, gallery.marks.len());
        Some(crate::a11y::GallerySnap {
            title: crate::i18n::tr("画廊").to_string(),
            count,
            cols,
            cells,
            view_h: grid.view_h,
            scrollable: grid.max_top() > 0,
            footer_h: grid.lay.footer,
            footer_left: foot.left,
            footer_detail: foot.detail,
            footer_right: foot.right,
        })
    }
}

#[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
impl App {
    /// An accessibility action targeting the gallery. Indices come from a tree
    /// built some redraws ago — the list can have reshuffled since, so every
    /// one is bounds-checked and a stale one is a silent no-op, never a panic
    /// (the tool panel's robustness lesson). Everything else converges into
    /// the very methods the mouse and the keyboard use.
    pub(super) fn gallery_a11y_act(
        &mut self,
        el: &winit::event_loop::ActiveEventLoop,
        act: crate::a11y::GalleryAct,
    ) {
        use crate::a11y::GalleryAct;
        if self.gallery.is_none() {
            return;
        }
        let count = self.list.len();
        match act {
            GalleryAct::Open(i) => {
                if i < count {
                    self.open_from_gallery(el, i);
                }
            }
            GalleryAct::FocusCell(i) => {
                // The Ctrl+arrow move: cursor and anchor walk over, the
                // selection is left alone — browsing must never destroy a
                // multi-selection the user is building.
                if i < count {
                    let sources = self.list.sources();
                    if let Some(gallery) = self.gallery.as_mut() {
                        gallery.move_cursor(i, sources.get(i).cloned());
                        gallery.anchor = i;
                        gallery.anchor_src = sources.get(i).cloned();
                    }
                    self.request_redraw();
                }
            }
            GalleryAct::RevealCell(i) => {
                if i < count {
                    if let Some(grid) = self.gallery_grid() {
                        let top = grid.reveal(i);
                        if let Some(gallery) = self.gallery.as_mut() {
                            gallery.scroll_to(top);
                        }
                        self.request_redraw();
                    }
                }
            }
            GalleryAct::ScrollDown | GalleryAct::ScrollUp => {
                // The plain-wheel quantum — one notch, no modifiers; the zoom
                // binding is a modified-wheel affair and does not apply here.
                let steps = if act == GalleryAct::ScrollDown {
                    1.0
                } else {
                    -1.0
                };
                if let Some(grid) = self.gallery_grid() {
                    let top = grid.scrolled(wheel_px(steps, grid.lay.row_pitch()));
                    if let Some(gallery) = self.gallery.as_mut() {
                        gallery.scroll_to(top);
                    }
                    self.request_redraw();
                }
            }
        }
    }
}
