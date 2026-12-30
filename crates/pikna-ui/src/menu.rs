//! 窗口内的弹出菜单。
//!
//! 三个系统上的右键菜单都是自己画的：Linux / macOS 上要原生菜单就得拖进 GTK / AppKit 的绑定，
//! 与“小巧”的目标不合；Windows 有现成的原生菜单，但它是浅色的，与窗口里其余的深色界面格格不入
//! （Issue #3，默认改用这个；设环境变量 `PIKNA_MENU=native` 可以改回原生菜单，屏幕阅读器通常读得到它）。
//! 配色、圆角与表单面板一致，键盘与鼠标的行为照原生菜单的习惯——
//! 方向键走动，→ / 回车展开子菜单，← / Esc 收起一级，按首字母跳到下一个以它开头的项，点到菜单外面就关掉。
//! 菜单放不进窗口时（比如小图的小窗口）纵向可以滚动。
//!
//! 本模块只管模型、布局、命中测试与绘制；选中了哪一项由 [`Outcome::Chosen`] 交还调用方。
//! 尺寸一律从 `em` 换算（随 DPI 缩放），文字宽度用与表单相同的估算，布局不依赖字体。

use std::borrow::Cow;

use super::canvas::Canvas;
use super::form::layout::{text_width, Rect};
use super::form::Key;
use super::icons::{self, Icon};
use super::text::Text;

/// One entry in a popup menu tree (owned or borrowed label, `\t` separates shortcut hint).
pub enum MenuEntry<'a> {
    Item {
        id: u32,
        label: Cow<'a, str>,
        checked: bool,
        enabled: bool,
    },
    Separator,
    /// Submenu entry expanding `items`.
    Submenu {
        label: Cow<'a, str>,
        items: Vec<MenuEntry<'a>>,
    },
}

/// One row of an open popup menu extracted for accessibility trees.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuRow<A> {
    Item {
        action: A,
        name: String,
        rect: (i32, i32, i32, i32),
        checked: bool,
        enabled: bool,
    },
    Sub {
        name: String,
        rect: (i32, i32, i32, i32),
        expanded: bool,
    },
}

/// One expansion level of an open popup menu extracted for accessibility trees.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuLevel<A> {
    pub rect: (i32, i32, i32, i32),
    pub rows: Vec<(usize, MenuRow<A>)>,
    pub hot: Option<usize>,
    pub parent_row: Option<usize>,
}

/// 一次输入的结果。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    /// 菜单还开着（界面可能变了，照常重绘即可）。
    Stay,
    /// 该关掉菜单，什么也不做。
    Close,
    /// 选中了编号为 `id` 的菜单项。
    Chosen(u32),
}

/// 菜单树的一个节点（拥有自己的字符串，不依赖构造它的 [`MenuEntry`]）。
#[derive(Clone, Debug)]
enum Node {
    Item {
        id: u32,
        label: String,
        /// 右对齐的快捷键提示；没有就是空串。
        shortcut: String,
        checked: bool,
        enabled: bool,
    },
    Separator,
    Sub {
        label: String,
        children: Vec<Node>,
    },
}

impl Node {
    fn from_entry(e: &MenuEntry) -> Node {
        match e {
            MenuEntry::Separator => Node::Separator,
            MenuEntry::Item {
                id,
                label,
                checked,
                enabled,
            } => {
                // 标签里 `\t` 后面是快捷键提示（Windows 原生菜单也是这个约定）
                let text: &str = label;
                let (label, shortcut) = text.split_once('\t').unwrap_or((text, ""));
                Node::Item {
                    id: *id,
                    label: label.to_string(),
                    shortcut: shortcut.to_string(),
                    checked: *checked,
                    enabled: *enabled,
                }
            }
            MenuEntry::Submenu { label, items } => Node::Sub {
                label: label.to_string(),
                children: items.iter().map(Node::from_entry).collect(),
            },
        }
    }

    /// 能被高亮、能被键盘走到的项。
    fn selectable(&self) -> bool {
        match self {
            Node::Item { enabled, .. } => *enabled,
            Node::Sub { .. } => true,
            Node::Separator => false,
        }
    }

    /// 标签的第一个字是 `c` 吗（不分大小写）；按首字母跳转用。
    fn starts_with(&self, c: char) -> bool {
        match self {
            Node::Item { label, .. } | Node::Sub { label, .. } => label
                .chars()
                .next()
                .is_some_and(|first| first.to_lowercase().eq(c.to_lowercase())),
            Node::Separator => false,
        }
    }
}

/// 随 `em` 缩放的尺寸。
#[derive(Clone, Copy)]
struct Metrics {
    em: i32,
    item_h: i32,
    sep_h: i32,
    pad_x: i32,
    pad_y: i32,
    /// 行首留给对勾的宽度。
    check_w: i32,
    /// 行尾留给子菜单箭头的宽度。
    arrow_w: i32,
    /// 标签与快捷键提示之间最小的空隙。
    gap: i32,
    radius: i32,
    /// 菜单与窗口边缘至少留的距离（放得下的时候）。
    edge: i32,
    /// 子菜单盖住父菜单右缘的宽度，看起来是从那一行里长出来的。
    overlap: i32,
    /// 滚轮滚一格走多远。
    wheel: i32,
}

impl Metrics {
    fn new(em: u32) -> Self {
        let em = em.max(8);
        let f = |k: f32| (em as f32 * k).round() as i32;
        // 比例照系统原生菜单量的：14 像素的字下一行 24 像素（从前 27 像素；原生菜单 12 像素的字，
        // 一行 22 像素），行与行之间、左右两边也都收紧了一些
        Self {
            em: em as i32,
            item_h: f(1.7),
            sep_h: f(0.6),
            pad_x: f(0.75),
            pad_y: f(0.25),
            check_w: f(1.35),
            arrow_w: f(1.1),
            gap: f(1.6),
            radius: f(0.4),
            edge: f(0.5),
            overlap: f(0.3),
            wheel: f(1.7) * 2,
        }
    }
}

/// 展开着的一级菜单。
#[derive(Clone, Debug)]
struct Level {
    /// 这一级在菜单树里的位置：从根出发每一步选了第几项；根是空的。
    path: Vec<usize>,
    rect: Rect,
    /// 各行相对内容顶端的（偏移，高度）。
    rows: Vec<(i32, i32)>,
    content_h: i32,
    hot: Option<usize>,
    /// 内容向上滚走了多少。
    scroll: i32,
}

impl Level {
    fn max_scroll(&self) -> i32 {
        (self.content_h - self.rect.h).max(0)
    }

    /// 第 `i` 行在窗口里的矩形（可能被滚到视口外）。
    fn row_rect(&self, i: usize) -> Rect {
        let (off, h) = self.rows[i];
        Rect::new(self.rect.x, self.rect.y + off - self.scroll, self.rect.w, h)
    }

    /// 第 `i` 行完全落在视口里吗。
    fn row_visible(&self, i: usize) -> bool {
        let r = self.row_rect(i);
        r.y >= self.rect.y && r.bottom() <= self.rect.bottom()
    }
}

/// 一级菜单摆在哪。
#[derive(Clone, Copy)]
enum Place {
    /// 根菜单：从指针处弹出。
    Root((i32, i32)),
    /// 子菜单：挨着父菜单的矩形，并与父菜单里那一行的顶端对齐。
    Beside { parent: Rect, row_top: i32 },
}

pub struct Menu {
    root: Vec<Node>,
    /// 当前展开的各级，第 0 级是根。
    levels: Vec<Level>,
    m: Metrics,
    win: (i32, i32),
}

fn px(v: i32) -> usize {
    v.max(0) as usize
}

impl Menu {
    /// 在窗口（`win` 为宽高）里从 `at` 处弹出菜单。
    pub fn open(entries: &[MenuEntry], at: (i32, i32), win: (i32, i32), em: u32) -> Self {
        let mut menu = Menu {
            root: entries.iter().map(Node::from_entry).collect(),
            levels: Vec::new(),
            m: Metrics::new(em),
            win,
        };
        let root = menu.make_level(Vec::new(), Place::Root(at));
        menu.levels.push(root);
        menu
    }

    fn nodes_at(&self, path: &[usize]) -> &[Node] {
        let mut nodes = self.root.as_slice();
        for &i in path {
            match nodes.get(i) {
                Some(Node::Sub { children, .. }) => nodes = children,
                Some(Node::Item { .. }) | Some(Node::Separator) | None => return &[],
            }
        }
        nodes
    }

    fn level_nodes(&self, level: usize) -> &[Node] {
        self.nodes_at(&self.levels[level].path)
    }

    fn has_sub(&self, level: usize) -> bool {
        self.level_nodes(level)
            .iter()
            .any(|n| matches!(n, Node::Sub { .. }))
    }

    /// 算出一级菜单的尺寸与位置。
    fn make_level(&self, path: Vec<usize>, place: Place) -> Level {
        let m = self.m;
        let nodes = self.nodes_at(&path);

        let (mut label_w, mut shortcut_w) = (0, 0);
        let mut has_sub = false;
        for n in nodes {
            match n {
                Node::Item {
                    label, shortcut, ..
                } => {
                    label_w = label_w.max(text_width(label, m.em));
                    shortcut_w = shortcut_w.max(text_width(shortcut, m.em));
                }
                Node::Sub { label, .. } => {
                    label_w = label_w.max(text_width(label, m.em));
                    has_sub = true;
                }
                Node::Separator => {}
            }
        }
        let w = 2 * m.pad_x
            + m.check_w
            + label_w
            + if shortcut_w > 0 {
                m.gap + shortcut_w
            } else {
                0
            }
            + if has_sub { m.arrow_w } else { 0 };

        let mut rows = Vec::with_capacity(nodes.len());
        let mut off = m.pad_y;
        for n in nodes {
            let h = if matches!(n, Node::Separator) {
                m.sep_h
            } else {
                m.item_h
            };
            rows.push((off, h));
            off += h;
        }
        let content_h = off + m.pad_y;

        // 比窗口还高：只露出放得下的一段，其余靠滚动
        let (win_w, win_h) = self.win;
        let h = content_h.min((win_h - 2 * m.edge).max(m.item_h).min(win_h.max(1)));
        let w = w.min(win_w.max(1));
        let fit = |pos: i32, size: i32, limit: i32| pos.min(limit - size).max(0);
        let (x, y) = match place {
            Place::Root((ax, ay)) => {
                // 右（下）边放不下就翻到指针左（上）边，两边都放不下才贴边
                let x = if ax + w <= win_w {
                    ax
                } else if ax - w >= 0 {
                    ax - w
                } else {
                    fit(ax, w, win_w)
                };
                let y = if ay + h <= win_h {
                    ay
                } else if ay - h >= 0 {
                    ay - h
                } else {
                    fit(ay, h, win_h)
                };
                (x, y)
            }
            Place::Beside { parent, row_top } => {
                let right = parent.right() - m.overlap;
                let x = if right + w <= win_w {
                    right
                } else {
                    parent.x + m.overlap - w
                };
                (fit(x, w, win_w), fit(row_top - m.pad_y, h, win_h))
            }
        };
        Level {
            path,
            rect: Rect::new(x, y, w, h),
            rows,
            content_h,
            hot: None,
            scroll: 0,
        }
    }

    /// 指针所在的最深一级。
    fn level_at(&self, x: i32, y: i32) -> Option<usize> {
        self.levels.iter().rposition(|l| l.rect.contains(x, y))
    }

    fn row_at(&self, level: usize, x: i32, y: i32) -> Option<usize> {
        let l = &self.levels[level];
        if !l.rect.contains(x, y) {
            return None;
        }
        (0..l.rows.len()).find(|&i| l.row_visible(i) && l.row_rect(i).contains(x, y))
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        self.level_at(x, y).is_some()
    }

    /// 根菜单在这个窗口里要靠滚动才看得全吗（测试用：右键菜单的分组要让默认大小的窗口放得下）。
    pub fn root_scrolls(&self) -> bool {
        self.levels.first().is_some_and(|l| l.max_scroll() > 0)
    }

    /// 收起 `level` 之后的所有级。
    fn collapse_after(&mut self, level: usize) {
        self.levels.truncate(level + 1);
    }

    /// 展开 `level` 级第 `row` 项的子菜单（不是子菜单就什么也不做）。返回子菜单所在的级。
    fn expand(&mut self, level: usize, row: usize) -> Option<usize> {
        if !matches!(self.level_nodes(level).get(row), Some(Node::Sub { .. })) {
            return None;
        }
        // 已经展开着这一项：别重来，免得丢了子菜单里的高亮与滚动
        if self
            .levels
            .get(level + 1)
            .is_some_and(|next| next.path.last() == Some(&row))
        {
            return Some(level + 1);
        }
        self.collapse_after(level);
        let parent = &self.levels[level];
        let mut path = parent.path.clone();
        path.push(row);
        let place = Place::Beside {
            parent: parent.rect,
            row_top: parent.row_rect(row).y,
        };
        let child = self.make_level(path, place);
        self.levels.push(child);
        Some(self.levels.len() - 1)
    }

    /// 指针移动：高亮指到的项，指到子菜单就展开，指到别的项就收起更深的子菜单。
    /// 返回界面有没有变（没变就不必重绘）。
    pub fn mouse_move(&mut self, x: i32, y: i32) -> bool {
        // 指到菜单外面：高亮与展开状态都保持原样
        let Some(level) = self.level_at(x, y) else {
            return false;
        };
        let (old_hot, old_depth) = (self.levels[level].hot, self.levels.len());
        let row = self.row_at(level, x, y);
        let nodes = self.level_nodes(level);
        let hot = row.filter(|&r| nodes[r].selectable());
        let is_sub = row.is_some_and(|r| matches!(nodes[r], Node::Sub { .. }));
        self.levels[level].hot = hot;
        match row {
            Some(r) if is_sub => {
                self.expand(level, r);
            }
            Some(_) | None => self.collapse_after(level),
        }
        hot != old_hot || self.levels.len() != old_depth
    }

    /// 按下鼠标键：按在菜单外面就关掉，按在菜单上等松开再选。
    pub fn mouse_down(&mut self, x: i32, y: i32) -> Outcome {
        if self.contains(x, y) {
            Outcome::Stay
        } else {
            Outcome::Close
        }
    }

    /// 松开鼠标键：落在可用的菜单项上就选中它。
    pub fn mouse_up(&mut self, x: i32, y: i32) -> Outcome {
        let Some(level) = self.level_at(x, y) else {
            return Outcome::Stay;
        };
        let Some(row) = self.row_at(level, x, y) else {
            return Outcome::Stay;
        };
        match &self.level_nodes(level)[row] {
            Node::Item {
                id, enabled: true, ..
            } => Outcome::Chosen(*id),
            Node::Sub { .. } => {
                self.expand(level, row);
                Outcome::Stay
            }
            Node::Item { enabled: false, .. } | Node::Separator => Outcome::Stay,
        }
    }

    /// 滚轮（`steps` 为正是向上滚）：指针在菜单上就滚那一级。
    /// 返回真表示滚轮归菜单了（不再去缩放图像）。
    pub fn wheel(&mut self, x: i32, y: i32, steps: f32) -> bool {
        let Some(level) = self.level_at(x, y) else {
            return false;
        };
        let by = (steps * self.m.wheel as f32).round() as i32;
        let l = &mut self.levels[level];
        l.scroll = (l.scroll - by).clamp(0, l.max_scroll());
        // 滚动之后指针下的行变了
        self.mouse_move(x, y);
        true
    }

    /// 键盘：方向键走动，→ 展开，← 收起，回车选中，Esc 退一级；按一个字母跳到下一个以它开头的项。
    pub fn key(&mut self, key: Key) -> Outcome {
        let last = self.levels.len() - 1;
        match key {
            Key::Down => self.step(last, 1),
            Key::Up => self.step(last, -1),
            Key::Home => self.jump(last, false),
            Key::End => self.jump(last, true),
            Key::Right => {
                if let Some(row) = self.levels[last].hot {
                    self.open_sub(last, row);
                }
            }
            Key::Left => {
                if last > 0 {
                    self.collapse_after(last - 1);
                }
            }
            Key::Enter | Key::Space => {
                if let Some(row) = self.levels[last].hot {
                    match &self.level_nodes(last)[row] {
                        Node::Item {
                            id, enabled: true, ..
                        } => return Outcome::Chosen(*id),
                        Node::Sub { .. } => self.open_sub(last, row),
                        Node::Item { enabled: false, .. } | Node::Separator => {}
                    }
                }
            }
            Key::Escape => {
                if last == 0 {
                    return Outcome::Close;
                }
                self.collapse_after(last - 1);
            }
            Key::Char(c) => self.type_ahead(last, c),
            Key::Tab | Key::Backspace | Key::Delete | Key::Insert | Key::PageUp | Key::PageDown => {
            }
        }
        Outcome::Stay
    }

    /// 按了一个字：在 `level` 级里走到下一个以它开头的、能选的项——从高亮项的下一行往后找，
    /// 到头了绕回，不分大小写；没有对上的就不动。Windows 的原生菜单也是这样按首字母跳的，
    /// 菜单改用自绘之后键盘这一条不能丢。中文标签的首字要靠输入法才打得出来，对不上也无妨。
    fn type_ahead(&mut self, level: usize, c: char) {
        let nodes = self.level_nodes(level);
        let n = nodes.len();
        let start = self.levels[level].hot.map_or(0, |h| h + 1);
        let target = (0..n)
            .map(|k| (start + k) % n)
            .find(|&i| nodes[i].selectable() && nodes[i].starts_with(c));
        if let Some(i) = target {
            self.set_hot(level, i);
        }
    }

    /// 键盘展开子菜单，并高亮其中第一个能选的项。
    fn open_sub(&mut self, level: usize, row: usize) {
        if let Some(child) = self.expand(level, row) {
            if self.levels[child].hot.is_none() {
                self.jump(child, false);
            }
        }
    }

    /// 在 `level` 级里按 `dir`（±1）走到下一个能选的项，到头了绕回另一端。
    fn step(&mut self, level: usize, dir: i32) {
        let nodes = self.level_nodes(level);
        let n = nodes.len() as i32;
        let start = match self.levels[level].hot {
            Some(h) => h as i32,
            None if dir > 0 => -1,
            None => n,
        };
        let target = (1..=n)
            .map(|k| (start + dir * k).rem_euclid(n.max(1)) as usize)
            .find(|&i| nodes.get(i).is_some_and(Node::selectable));
        if let Some(i) = target {
            self.set_hot(level, i);
        }
    }

    /// 走到第一个（`end == false`）或最后一个能选的项。
    fn jump(&mut self, level: usize, end: bool) {
        let nodes = self.level_nodes(level);
        let found = if end {
            nodes.iter().rposition(Node::selectable)
        } else {
            nodes.iter().position(Node::selectable)
        };
        if let Some(i) = found {
            self.set_hot(level, i);
        }
    }

    /// 高亮 `row`，必要时滚动让它露出来，并收起不属于它的子菜单。
    fn set_hot(&mut self, level: usize, row: usize) {
        self.collapse_after(level);
        let pad = self.m.pad_y;
        let l = &mut self.levels[level];
        l.hot = Some(row);
        let (off, h) = l.rows[row];
        if off - l.scroll < pad {
            l.scroll = off - pad;
        } else if off + h - l.scroll > l.rect.h - pad {
            l.scroll = off + h - l.rect.h + pad;
        }
        l.scroll = l.scroll.clamp(0, l.max_scroll());
    }

    /// Extract what the accessibility tree needs: visible rows of every level
    /// with their window-coordinate rectangles, the hot row per level and the
    /// submenu linkage. `actions` is the popup's id → action table (item ids
    /// count from 1). Rows scrolled out of view are skipped — keyboard
    /// navigation auto-scrolls, so everything stays reachable without the tree
    /// offering scroll actions. Ungated pure extraction: the tree construction
    /// is platform-independent, and testing this on every platform is exactly
    /// what covers the platforms none of the developers can boot.
    pub fn snap<A: Copy>(&self, actions: &[A]) -> Vec<MenuLevel<A>> {
        let mut out = Vec::with_capacity(self.levels.len());
        for (depth, level) in self.levels.iter().enumerate() {
            let nodes = self.level_nodes(depth);
            let mut rows = Vec::new();
            for (i, node) in nodes.iter().enumerate() {
                // Rows scrolled out of view are skipped — except one the next
                // level expands from: dropping it would orphan the whole
                // submenu in the tree. Its rectangle then honestly sits outside
                // the viewport, which is exactly where it is on screen.
                let linkage = self
                    .levels
                    .get(depth + 1)
                    .is_some_and(|next| next.path.last() == Some(&i));
                if !level.row_visible(i) && !linkage {
                    continue;
                }
                let r = level.row_rect(i);
                let rect = (r.x, r.y, r.w, r.h);
                let row = match node {
                    Node::Item {
                        id,
                        label,
                        shortcut,
                        checked,
                        enabled,
                    } => {
                        let name = if shortcut.is_empty() {
                            label.clone()
                        } else {
                            format!("{label} {shortcut}")
                        };
                        let action = actions.get((*id as usize).wrapping_sub(1)).copied();
                        let Some(action) = action else { continue };
                        MenuRow::Item {
                            action,
                            name,
                            rect,
                            checked: *checked,
                            enabled: *enabled,
                        }
                    }
                    Node::Sub { label, .. } => {
                        // 展开着吗：下一级存在、且就是从这一行挂出来的
                        let expanded = self
                            .levels
                            .get(depth + 1)
                            .is_some_and(|next| next.path.last() == Some(&i));
                        MenuRow::Sub {
                            name: label.clone(),
                            rect,
                            expanded,
                        }
                    }
                    // 分隔线不进树：它不带信息，读屏念它纯属噪音
                    Node::Separator => continue,
                };
                rows.push((i, row));
            }
            out.push(MenuLevel {
                rect: (level.rect.x, level.rect.y, level.rect.w, level.rect.h),
                rows,
                hot: level.hot,
                parent_row: if depth == 0 {
                    None
                } else {
                    level.path.last().copied()
                },
            });
        }
        out
    }

    /// 画出展开着的各级菜单。没有字体时什么也不画。
    pub fn draw(&self, c: &mut Canvas, text: &mut Text, em: u32) {
        if !text.available() {
            return;
        }
        for level in 0..self.levels.len() {
            self.draw_level(c, text, em, level);
        }
    }

    fn draw_level(&self, c: &mut Canvas, text: &mut Text, em: u32, li: usize) {
        let theme = c.theme;
        let m = self.m;
        let level = &self.levels[li];
        let r = level.rect;
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        c.fill_round_rect(
            r.x,
            r.y,
            px(r.w),
            px(r.h),
            px(m.radius),
            theme.menu.panel_bg,
        );
        c.stroke_round_rect(
            r.x,
            r.y,
            px(r.w),
            px(r.h),
            px(m.radius),
            1,
            theme.panel_edge,
        );
        let lh = text.line_height(em);
        let arrow_w = if self.has_sub(li) { m.arrow_w } else { 0 };
        for (i, node) in self.level_nodes(li).iter().enumerate() {
            if !level.row_visible(i) {
                continue;
            }
            let row = level.row_rect(i);
            let hot = level.hot == Some(i);
            let ty = row.y + (row.h - lh) / 2;
            let (tx, right) = (row.x + m.pad_x + m.check_w, row.right() - m.pad_x);
            if hot {
                let (x, w) = (row.x + m.edge / 2, row.w - m.edge);
                c.fill_round_rect(
                    x,
                    row.y,
                    px(w),
                    px(row.h),
                    px(m.radius / 2 + 1),
                    theme.selection,
                );
            }
            match node {
                Node::Separator => {
                    let (x, w) = (row.x + m.pad_x, row.w - 2 * m.pad_x);
                    c.fill_rect(x, row.y + row.h / 2, px(w), 1, theme.rule);
                }
                Node::Item {
                    label,
                    shortcut,
                    checked,
                    enabled,
                    ..
                } => {
                    let (color, dim) = if *enabled {
                        (theme.text, theme.muted)
                    } else {
                        (theme.disabled, theme.disabled)
                    };
                    if *checked {
                        let size = px(m.check_w * 3 / 4);
                        let mask = icons::render(Icon::Check, size);
                        let (x, y) = (row.x + m.pad_x, row.y + (row.h - size as i32) / 2);
                        let tick = if hot { theme.text } else { theme.accent };
                        c.blit_mask(x, y, size, size, &mask, tick);
                    }
                    let mut room = right - arrow_w - tx;
                    if !shortcut.is_empty() {
                        let s = text.ellipsize(shortcut, em, (r.w / 2).max(1));
                        let w = text.width(&s, em);
                        text.draw(c, right - arrow_w - w, ty, &s, em, dim);
                        room -= w + m.gap;
                    }
                    let label = text.ellipsize(label, em, room.max(1));
                    text.draw(c, tx, ty, &label, em, color);
                }
                Node::Sub { label, .. } => {
                    let label = text.ellipsize(label, em, (right - m.arrow_w - tx).max(1));
                    text.draw(c, tx, ty, &label, em, theme.text);
                    let size = px(m.arrow_w * 2 / 3);
                    let mask = icons::render(Icon::Next, size);
                    let (x, y) = (right - size as i32, row.y + (row.h - size as i32) / 2);
                    c.blit_mask(x, y, size, size, &mask, theme.text);
                }
            }
        }
        // 还能往上 / 往下滚：在边上画一个小三角提示
        let tri = (m.item_h / 5).max(2);
        if level.scroll > 0 {
            triangle(c, r.x + r.w / 2, r.y + m.pad_y + 1, tri, true, theme.muted);
        }
        if level.scroll < level.max_scroll() {
            triangle(
                c,
                r.x + r.w / 2,
                r.bottom() - m.pad_y - 2 - tri,
                tri,
                false,
                theme.muted,
            );
        }
    }

    // ---- 供测试查看的状态 ----

    #[cfg(test)]
    fn depth(&self) -> usize {
        self.levels.len()
    }

    /// 最深一级里高亮项的标签。
    #[cfg(test)]
    fn hot_label(&self) -> Option<&str> {
        let last = self.levels.len() - 1;
        let row = self.levels[last].hot?;
        match &self.level_nodes(last)[row] {
            Node::Item { label, .. } | Node::Sub { label, .. } => Some(label),
            Node::Separator => None,
        }
    }

    /// 第 `level` 级第 `row` 行的中心点（窗口坐标）。
    #[cfg(test)]
    fn center_of(&self, level: usize, row: usize) -> (i32, i32) {
        let r = self.levels[level].row_rect(row);
        (r.x + r.w / 2, r.y + r.h / 2)
    }
}

/// 在 `y` 起的 `h` 行里画一个朝上（尖在上）或朝下（尖在下）的小实心三角，中轴在 `cx`。
fn triangle(c: &mut Canvas, cx: i32, y: i32, h: i32, up: bool, color: u32) {
    for k in 0..h {
        let half = if up { k } else { h - 1 - k };
        c.fill_rect(cx - half, y + k, (2 * half + 1) as usize, 1, color);
    }
}

#[cfg(test)]
mod tests;
