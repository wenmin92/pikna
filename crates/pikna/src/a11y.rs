//! Accessibility tree for the custom-drawn UI (Issue #35): what a screen reader
//! is told about the window.
//!
//! The module splits in two halves:
//!
//! - pure tree construction ([`Snapshot`] → `tree::build`): platform-independent
//!   data in, `accesskit` nodes out. It compiles only where a platform adapter
//!   can consume the tree (Windows/macOS with the `a11y` feature); the logic is
//!   platform-independent by construction, so testing it there covers every
//!   platform — running the same pure data transformation on Linux would add no
//!   signal, and compiling it there would be dead weight.
//! - [`Host`]: owns the `accesskit_winit` adapter and the change detection, and
//!   is a no-op stub where the platform adapters are not linked (Linux, where the
//!   feature costs about 1.8 MiB of D-Bus plumbing the project decided not to pay
//!   by default — see the decision record in #35).
//!
//! Updates are pushed whole but only when the snapshot actually changes: the tree
//! is a handful of nodes, so diffing it node by node would buy nothing, while
//! pushing on every redraw would spam the accessibility pipeline for nothing
//! (redraws happen for zooming, panning, animating — none of which changes the
//! semantic tree).
//!
//! Coordinates: bounds are physical pixels relative to the window origin, the
//! same space the software renderer paints in.

use crate::i18n::{n_, Msg};
use crate::ui::toolbar::{Action, Face};

/// Whether the accessibility plumbing talks to anything on this build: the platform
/// adapters exist on Windows and macOS with the `a11y` feature. Where this is false
/// the snapshot is not even gathered — formatting strings for a tree nobody can
/// consume would be pure waste (the constant folds the branch away at compile time).
pub const HOST_ACTIVE: bool = cfg!(all(feature = "a11y", any(windows, target_os = "macos")));

/// One toolbar button as the tree needs it.
#[derive(Clone, Debug, PartialEq)]
pub struct ButtonSpec {
    /// What the button does — the same `Action` mouse clicks and hotkeys end up in.
    pub action: Action,
    /// Accessible name (already localized).
    pub name: String,
    /// Left edge in window coordinates (physical pixels).
    pub x: i32,
    /// Width in physical pixels. Buttons fill the bar vertically, so the height
    /// is the bar's height rather than per-button data.
    pub w: i32,
    pub enabled: bool,
}

/// One row of the open popup menu as the tree needs it. Rows are extracted with
/// their absolute index inside their level — the linkage between a submenu and
/// the row it expands from is expressed in those indices.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuRow {
    /// A plain or checkable item. `checked` is `Some(true)` only for items the
    /// menu model draws a checkmark on — the model cannot tell a plain item from
    /// an unchecked checkable one, so unchecked rows are plain (the state still
    /// announces correctly: checked rows are checkboxes, the rest are not).
    Item {
        /// What choosing it runs — the same `Action` the mouse path ends up in.
        action: Action,
        /// Accessible name: localized label with the shortcut hint folded in.
        name: String,
        /// Row rectangle in window coordinates.
        rect: (i32, i32, i32, i32),
        checked: bool,
        enabled: bool,
    },
    /// A submenu entry. When `expanded`, its items are the rows of the next level.
    Sub {
        name: String,
        rect: (i32, i32, i32, i32),
        expanded: bool,
    },
}

/// One expansion level of the open menu: the root menu at index 0, each further
/// one a submenu hanging off `parent_row` (an absolute row index) of the previous
/// level. Only rows at least inside the viewport are extracted — keyboard
/// navigation auto-scrolls, so everything is reachable without scroll actions.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuLevel {
    /// Level rectangle in window coordinates.
    pub rect: (i32, i32, i32, i32),
    /// Visible rows as (absolute row index, row) pairs.
    pub rows: Vec<(usize, MenuRow)>,
    /// Highlighted row (absolute index) when this level has one — the menu's
    /// keyboard focus. Input is captive to the menu while it is open, so the
    /// tree focus mirrors the hot row of the deepest level that has one.
    pub hot: Option<usize>,
    /// The absolute row index in the previous level this submenu expands from;
    /// `None` for the root level.
    pub parent_row: Option<usize>,
}

/// What a clickable target on the welcome card does. The Open button needs no
/// variant of its own — it is the plain `Action::Open` and rides the `App` arm.
#[cfg_attr(
    not(all(feature = "a11y", any(windows, target_os = "macos"))),
    allow(dead_code)
)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WelcomeAct {
    /// Open the n-th recent file — the same index the mouse click hit-tests to.
    OpenRecent(usize),
    /// Clear the recent-files list.
    ClearRecent,
    /// Answer the keymap preset question with the picked preset.
    PickPreset(crate::keymap::Preset),
}

/// What a cell or the wall itself in the gallery does when a client targets
/// it. Indices are the list positions the keyboard and the hit-test use;
/// every one is bounds-checked at dispatch — a stale tree must never panic
/// (the list can reshuffle under an in-flight action).
#[cfg_attr(
    not(all(feature = "a11y", any(windows, target_os = "macos"))),
    allow(dead_code)
)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GalleryAct {
    /// Open the i-th picture — the mouse plain-click, atomically: the
    /// selection collapses to it and it opens (the gallery closes). Invoke,
    /// Select and every other activation land here, because accesskit's
    /// vocabulary folds them all into one Click.
    Open(usize),
    /// Move the cursor onto the i-th cell — the Ctrl+arrow equivalent: cursor
    /// and anchor walk over, the selection is left alone. This is what a
    /// client pointing the focus at a cell means: browsing, not disturbing.
    FocusCell(usize),
    /// Scroll the wall so the i-th cell shows (UIA's ScrollIntoView).
    RevealCell(usize),
    /// Scroll the wall one wheel-notch down or up.
    ScrollDown,
    ScrollUp,
}

/// What a cell in the thumbnail strip does when a client targets it. One
/// variant only: the strip has no cursor, no scroll of its own and no
/// activation separate from selection — clicking a cell IS going to that
/// picture, exactly what selecting it means in the client too.
#[cfg_attr(
    not(all(feature = "a11y", any(windows, target_os = "macos"))),
    allow(dead_code)
)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StripAct {
    /// Go to the i-th picture — the mouse plain-click, atomically (unsaved
    /// edits ask first, as with every navigation). Select, Invoke and every
    /// other activation land here, because accesskit's vocabulary folds them
    /// all into one Click.
    Jump(usize),
}

/// What a button inside an open modal dialog does when targeted by an a11y client.
#[cfg_attr(
    not(all(feature = "a11y", any(windows, target_os = "macos"))),
    allow(dead_code)
)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ModalAct {
    Click(usize),
    Focus(usize),
}

/// What a node in the main window's tree does when a client targets it: one of
/// the app's own commands (toolbar buttons, menu rows — the same `Action` the
/// mouse and the keyboard end up in), a form action inside the open tool panel
/// (the same `FormAct` the settings window's tree dispatches), or a target on
/// the welcome card. The type itself is ungated (it is a type parameter of the
/// window's host field); its variants are constructed only where the
/// construction half compiles.
#[cfg_attr(
    not(all(feature = "a11y", any(windows, target_os = "macos"))),
    allow(dead_code)
)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MainAct {
    App(Action),
    Tool(crate::ui::form::a11y::FormAct),
    Welcome(WelcomeAct),
    Gallery(GalleryAct),
    Strip(StripAct),
    Modal(ModalAct),
}

/// One line of text on the welcome card: what it says and where (the line's
/// own top-left in window coordinates — a line's height is one em of its tier).
#[derive(Clone, Debug, PartialEq)]
pub struct WelcomeLine {
    pub text: String,
    pub x: i32,
    pub y: i32,
    pub h: i32,
}

/// The welcome card, while the window is empty and the card fits. Everything
/// is copied out of the painted layout, so the tree matches exactly what is on
/// screen — the same discipline as the toolbar.
#[derive(Clone, Debug, PartialEq)]
pub struct WelcomeSnap {
    /// The whole card's rectangle.
    pub rect: (i32, i32, i32, i32),
    pub title: WelcomeLine,
    pub lead: Vec<WelcomeLine>,
    /// The Open button: its rectangle and the label as painted (shortcut hint
    /// included, already ellipsized to fit).
    pub open: ((i32, i32, i32, i32), String),
    /// The keymap preset question, while it is being asked.
    pub preset: Option<WelcomePreset>,
    /// The recent-files section: rows in painted order, indices are the
    /// hit-test indices the mouse path uses.
    pub recents: Option<WelcomeRecents>,
    pub tips: Vec<WelcomeLine>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WelcomePreset {
    pub caption: Vec<WelcomeLine>,
    /// Each button: rectangle, the preset's name, its one-line description.
    pub general: ((i32, i32, i32, i32), String, String),
    pub vieas: ((i32, i32, i32, i32), String, String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct WelcomeRecents {
    pub title: WelcomeLine,
    /// The clear target: rectangle and its text.
    pub clear: ((i32, i32, i32, i32), String),
    pub rows: Vec<((i32, i32, i32, i32), String)>,
}

/// One visible cell of the gallery wall. Everything is copied out of the same
/// grid math the paint path uses, so the tree matches exactly what is on
/// screen — position included.
#[derive(Clone, Debug, PartialEq)]
pub struct GalleryCellSnap {
    /// The list index — the identity the keyboard cursor and the hit-test use,
    /// and the node id discriminator (stable across scrolling).
    pub index: usize,
    /// The file's base name as painted under the cell (names off in the
    /// settings still names the cell — a screen reader cannot see the picture).
    pub name: String,
    /// The cell's rectangle in window coordinates.
    pub rect: (i32, i32, i32, i32),
    /// The keyboard cursor is on this cell — the tree focus mirrors it.
    pub cursor: bool,
    pub col: usize,
    pub row: usize,
}

/// The gallery wall while it covers the window. Only the visible cells are in
/// it — the same viewport window the paint loop itself uses (`grid.visible()`),
/// so a thousand-picture folder costs no more nodes than a full screen.
#[derive(Clone, Debug, PartialEq)]
pub struct GallerySnap {
    /// The wall's own name ("Gallery" in the ui language) — the grid's label.
    pub title: String,
    /// Total pictures in the list (the size of set every cell reports).
    pub count: usize,
    pub cols: usize,
    /// Visible cells in list order.
    pub cells: Vec<GalleryCellSnap>,
    /// The grid area's height (the wall above the footer) and whether the wall
    /// can scroll at all.
    pub view_h: i32,
    pub scrollable: bool,
    /// The footer strip: its height and its three texts as painted (the cursor
    /// file's name, its detail, the position and hints).
    pub footer_h: i32,
    pub footer_left: String,
    pub footer_detail: String,
    pub footer_right: String,
}

/// One visible cell of the thumbnail strip. The strip paints no names under
/// its cells — the tree must carry them (a screen reader cannot see the
/// thumbnail), with the badge folded in like the menu does with shortcuts.
#[derive(Clone, Debug, PartialEq)]
pub struct StripCellSnap {
    /// The list index — the identity the hit-test uses, and the node id
    /// discriminator (stable across the strip's scrolling).
    pub index: usize,
    /// The file's base name, with the badge (animation frames, document
    /// pages) folded in when there is one.
    pub name: String,
    /// The cell's rectangle in window coordinates.
    pub rect: (i32, i32, i32, i32),
    /// This cell is the picture on screen right now — the one honest meaning
    /// of "selected" here: the strip is a single-choice list where choosing
    /// IS navigating, so a Select() reaching a cell always flips its state
    /// and the click always fires (no cell ever gets stuck unopenable the
    /// way the gallery's marks would).
    pub current: bool,
}

/// The thumbnail strip while it is on screen. Only the visible cells are in
/// it — the same window the paint loop itself fills — with the positions in
/// the whole list carried on every cell.
#[derive(Clone, Debug, PartialEq)]
pub struct StripSnap {
    /// The strip's own name ("thumbnail strip" in the ui language) — the
    /// list's label.
    pub title: String,
    /// Total pictures in the list (the container's size of set).
    pub count: usize,
    /// Visible cells in list order.
    pub cells: Vec<StripCellSnap>,
    /// The strip's rectangle in window coordinates.
    pub rect: (i32, i32, i32, i32),
}

/// One clickable button inside an open modal dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct ModalButtonSnap {
    pub name: String,
    pub rect: (i32, i32, i32, i32),
}

/// Active modal dialog while on screen (Issue #83).
#[derive(Clone, Debug, PartialEq)]
pub struct ModalSnap {
    pub title: String,
    pub body: String,
    pub rect: (i32, i32, i32, i32),
    pub buttons: Vec<ModalButtonSnap>,
    pub focus: usize,
}

/// Everything the tree is built from. Compared as a whole to decide whether the
/// tree changed since the last push — derive `PartialEq` is the change detection.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    /// Window title; doubles as the root node's name.
    pub title: String,
    /// The window's width in pixels — full-width strips (the gallery's grid
    /// and footer) are bounded with it.
    pub w: i32,
    /// Toolbar buttons in layout order; empty when the bar is hidden (it shows
    /// only while the pointer is at the top edge — keyboard users reach the same
    /// actions through hotkeys, which are the primary keyboard path).
    pub toolbar: Vec<ButtonSpec>,
    /// Toolbar height in physical pixels when visible.
    pub bar_h: i32,
    /// Alt text for the canvas: what the picture is. `None` when there is no
    /// picture (empty window — the welcome card's text is not interactive).
    pub canvas_alt: Option<String>,
    /// Canvas rectangle in window coordinates (the area the picture is painted in).
    pub canvas_rect: (i32, i32, i32, i32),
    /// Status bar content (left info, right edit state) when the edit view shows
    /// it; `None` in the plain viewing mode.
    pub status: Option<(String, String)>,
    /// Status bar rectangle in window coordinates.
    pub status_rect: (i32, i32, i32, i32),
    /// The popup menu while it is open. Its presence also marks the rest of the
    /// window as input-inert: clicks outside a menu only close it, so no other
    /// node advertises actions then.
    pub menu: Option<Vec<MenuLevel>>,
    /// The open tool panel's form. While a tool is open the keyboard is captive
    /// to it (Esc cancels, Enter applies — hotkeys do not fire), so it is the
    /// window's one interactive surface and everything else stays inert.
    pub tool: Option<crate::ui::form::a11y::FormSnapshot>,
    /// The welcome card, while the window is empty. The card is mouse-driven —
    /// the keyboard reaches everything on it through shortcuts instead — so its
    /// targets advertise clicks but never take the focus.
    pub welcome: Option<WelcomeSnap>,
    /// The gallery wall while it is open and visible. It covers the whole
    /// window when it is — the canvas, the strip and the toolbar are not on
    /// screen then and their snapshot fields are empty, so the tree never
    /// claims otherwise.
    pub gallery: Option<GallerySnap>,
    /// The thumbnail strip while it is on screen: on, non-empty, and not
    /// covered by the gallery or the side-by-side comparison.
    pub strip: Option<StripSnap>,
    /// Active centered modal dialog (`Unsaved`, `UpdateNewer`, `UpdateFailed`).
    /// While open, all other surfaces are input-inert and focus lands on the
    /// modal's focused action button.
    pub modal: Option<ModalSnap>,
}

/// Accessible name for an icon-only toolbar button. Text-faced buttons already
/// carry their label in the face; only the icons need this table. Strings are the
/// same ones the popup menu uses, so they are already translated — new entries
/// would mean re-translation for no user-visible difference.
fn icon_name(action: Action) -> Option<Msg> {
    Some(match action {
        Action::Prev => n_("上一张"),
        Action::Next => n_("下一张"),
        Action::ZoomOut => n_("缩小"),
        Action::ZoomIn => n_("放大"),
        Action::Fit => n_("适应屏幕"),
        Action::Open => n_("打开…"),
        Action::Save => n_("另存为…"),
        Action::EditView => n_("编辑视图"),
        Action::Info => n_("显示信息"),
        Action::Minimize => n_("窗口最小化"),
        Action::Fullscreen => n_("全屏"),
        Action::Close => n_("退出"),
        Action::Undo => n_("撤销"),
        Action::Redo => n_("重做"),
        _ => return None,
    })
}

/// Name a toolbar button: the face's own text when it has one, the icon table
/// otherwise. `None` means the button has no business being named (should not
/// happen for the current bars; such a button is skipped rather than exposed
/// nameless — a nameless button is worse than a missing one).
pub fn button_name(action: Action, face: Face) -> Option<String> {
    match face {
        Face::Label(m) | Face::Menu(m) => Some(m.tr().to_string()),
        Face::Icon(_) => icon_name(action).map(|m| m.tr().to_string()),
    }
}

/// The built tree plus the node-id → action lookup for incoming action requests.
/// `A` is the caller's action type: toolbar actions for the main window, form
/// actions for the settings one. Gated with the construction half: nothing reads
/// it where no adapter consumes trees (the stub host takes its builder as an
/// unconstrained type parameter instead — the active platforms type-check it).
#[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
pub struct BuiltTree<A> {
    pub update: accesskit::TreeUpdate,
    /// Reverse lookup for action requests, keyed by the node AND the accesskit
    /// action type — one node can offer several (focus, click, value setting).
    pub actions: Vec<(accesskit::NodeId, accesskit::Action, A)>,
}

/// Rect helper shared by the tree builders: window coordinates (physical
/// pixels) into accesskit geometry.
#[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
pub(crate) fn a11y_rect(x: i32, y: i32, w: i32, h: i32) -> accesskit::Rect {
    accesskit::Rect {
        x0: x as f64,
        y0: y as f64,
        x1: (x + w) as f64,
        y1: (y + h) as f64,
    }
}

/// The construction half: accesskit nodes out of snapshot data.
#[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
pub mod tree {
    use accesskit::{Action as A11yAction, Node, NodeId, Role, TreeId, TreeInfo, TreeUpdate};

    use super::{a11y_rect as rect, BuiltTree, MainAct, MenuRow, Snapshot};
    use crate::ui::toolbar::Action;

    /// Fixed node ids: the parts that always exist keep stable ids so a client
    /// tracking them (focus in particular) is not confused by rebuilds.
    pub const ROOT: NodeId = NodeId(1);
    const CANVAS: NodeId = NodeId(2);
    const TOOLBAR: NodeId = NodeId(3);
    const STATUS: NodeId = NodeId(4);
    /// Toolbar buttons get sequential ids starting here; they are looked up in the
    /// action map rebuilt together with the tree, so stability across rebuilds is
    /// not needed.
    const FIRST_BUTTON: u64 = 100;
    const MENU: NodeId = NodeId(5);
    /// The tool panel's container node.
    const PANEL: NodeId = NodeId(6);
    /// Menu rows get sequential ids starting here, on the same rebuild-and-lookup
    /// terms as the toolbar buttons.
    const FIRST_MENU_ROW: u64 = 1000;
    /// The embedded form's ids start here: its stride is 1,000 per field, so a
    /// round hundred fields fit before any collision with the next embedder.
    const TOOL_FORM_BASE: u64 = 100_000;
    /// The welcome card's container node.
    const WELCOME: NodeId = NodeId(7);
    /// The card's inner nodes count up from here — a handful of texts, two
    /// buttons and at most five recent rows fit easily before the next base.
    const FIRST_WELCOME: u64 = 200_000;
    /// The gallery wall's grid node and its footer.
    const GRID: NodeId = NodeId(8);
    const GALLERY_FOOTER: NodeId = NodeId(9);
    /// The thumbnail strip's list node.
    const STRIP: NodeId = NodeId(10);
    /// The modal dialog container node and its body/button node id range.
    const MODAL: NodeId = NodeId(11);
    const MODAL_BODY: NodeId = NodeId(12);
    const FIRST_MODAL_BUTTON: u64 = 500_000;
    /// A cell's node id is this base plus its LIST INDEX — the identity stays
    /// stable as the wall scrolls and cells enter and leave the viewport, so a
    /// client watching one cell keeps it across tree updates.
    const FIRST_GALLERY_CELL: u64 = 300_000;
    /// Strip cells key on the list index, in their own range.
    const FIRST_STRIP_CELL: u64 = 400_000;

    /// The main window tree's `BuiltTree` instantiation, under its original
    /// short name (the action type grew arms as the tree learned the menu and
    /// the tool panels; the name stayed).
    pub type Built = BuiltTree<MainAct>;

    /// Build the full tree for a snapshot. The focus is always the root: keyboard
    /// input in pikna is global (hotkeys), there is no intra-window focus travel —
    /// pretending buttons could be focused would promise a keyboard interaction that
    /// does not exist.
    pub fn build(snap: &Snapshot) -> Built {
        let mut nodes = Vec::new();
        let mut actions = Vec::new();
        let mut root_children = Vec::new();

        // While the menu or a tool panel is open the rest of the window is
        // input-inert: clicking outside a menu only closes it, and a captive
        // tool swallows the keyboard whole. Nodes stay in the tree (they are
        // still on screen) but advertise nothing — an InvokePattern that does
        // nothing when invoked is worse than none.
        let inert = snap.menu.is_some() || snap.tool.is_some() || snap.modal.is_some();
        if !snap.toolbar.is_empty() {
            let mut toolbar = Node::new(Role::Toolbar);
            let mut kids = Vec::new();
            for (i, b) in snap.toolbar.iter().enumerate() {
                let id = NodeId(FIRST_BUTTON + i as u64);
                let mut node = Node::new(Role::Button);
                node.set_label(b.name.clone());
                node.set_bounds(rect(b.x, 0, b.w, snap.bar_h));
                if b.enabled && !inert {
                    node.add_action(A11yAction::Click);
                    actions.push((id, A11yAction::Click, MainAct::App(b.action)));
                } else if !b.enabled {
                    node.set_disabled();
                }
                kids.push(id);
                nodes.push((id, node));
            }
            toolbar.set_children(kids);
            toolbar.set_bounds(rect(
                0,
                0,
                snap.toolbar.last().map(|b| b.x + b.w).unwrap_or(0),
                snap.bar_h,
            ));
            nodes.push((TOOLBAR, toolbar));
            root_children.push(TOOLBAR);
        }

        let mut root = Node::new(Role::Window);
        root.set_label(snap.title.clone());

        if let Some(alt) = &snap.canvas_alt {
            let mut canvas = Node::new(Role::Image);
            canvas.set_label(alt.clone());
            let (x, y, w, h) = snap.canvas_rect;
            canvas.set_bounds(rect(x, y, w, h));
            nodes.push((CANVAS, canvas));
            root_children.push(CANVAS);
        }

        if let Some((left, right)) = &snap.status {
            let mut status = Node::new(Role::Status);
            let text = if right.is_empty() {
                left.clone()
            } else if left.is_empty() {
                right.clone()
            } else {
                format!("{left} {right}")
            };
            status.set_label(text);
            let (x, y, w, h) = snap.status_rect;
            status.set_bounds(rect(x, y, w, h));
            nodes.push((STATUS, status));
            root_children.push(STATUS);
        }

        // The popup menu: a Menu node for the root level, rows of deeper levels
        // nested under the submenu row they expand from. Two passes: allocate
        // row ids first so the parent-child wiring can resolve rows of levels
        // built later, then build the nodes.
        let mut focus = ROOT;
        if let Some(levels) = &snap.menu {
            let mut ids: Vec<Vec<(usize, NodeId)>> = Vec::new(); // per level: (row index, id)
            let mut next_id = FIRST_MENU_ROW;
            for level in levels {
                let mut per = Vec::new();
                for &(index, _) in &level.rows {
                    per.push((index, NodeId(next_id)));
                    next_id += 1;
                }
                ids.push(per);
            }
            // The deepest highlighted row is where the keyboard is: input is
            // captive to the menu while it is open.
            let mut hot: Option<(usize, usize)> = None;
            for (depth, level) in levels.iter().enumerate() {
                if let Some(row) = level.hot {
                    hot = Some((depth, row));
                }
            }
            for (depth, level) in levels.iter().enumerate() {
                for &(index, ref row) in &level.rows {
                    let id = ids[depth]
                        .iter()
                        .find(|&&(i, _)| i == index)
                        .map(|&(_, id)| id)
                        .expect("ids allocated for every row");
                    // An expanded submenu row carries the next level's rows as
                    // children — the levels are a chain, so depth + 1 is its
                    // expansion when it exists and hangs off this very row.
                    let expansion: Option<Vec<NodeId>> = levels
                        .get(depth + 1)
                        .filter(|next| next.parent_row == Some(index))
                        .map(|_| ids[depth + 1].iter().map(|&(_, id)| id).collect());
                    let mut node = match row {
                        MenuRow::Item {
                            action,
                            name,
                            rect: (x, y, w, h),
                            checked,
                            enabled,
                        } => {
                            // Checked rows are checkboxes: the checkmark the menu
                            // draws on them is exactly a toggled-on state. The
                            // model cannot tell plain items from unchecked
                            // checkable ones, so unchecked rows stay plain.
                            let mut node = Node::new(if *checked {
                                Role::MenuItemCheckBox
                            } else {
                                Role::MenuItem
                            });
                            node.set_label(name.clone());
                            node.set_bounds(rect(*x, *y, *w, *h));
                            if *checked {
                                node.set_toggled(accesskit::Toggled::True);
                            }
                            if *enabled {
                                node.add_action(A11yAction::Click);
                                actions.push((id, A11yAction::Click, MainAct::App(*action)));
                            } else {
                                node.set_disabled();
                            }
                            node
                        }
                        MenuRow::Sub {
                            name,
                            rect: (x, y, w, h),
                            expanded,
                        } => {
                            let mut node = Node::new(Role::MenuItem);
                            node.set_label(name.clone());
                            node.set_bounds(rect(*x, *y, *w, *h));
                            node.set_expanded(*expanded);
                            // Not clickable on its own: expanding is what arrows
                            // and hovering do, and the tree already shows the
                            // expansion — invoking it would promise more.
                            node
                        }
                    };
                    if let Some(children) = expansion {
                        node.set_children(children);
                    }
                    if hot == Some((depth, index)) {
                        focus = id;
                    }
                    nodes.push((id, node));
                }
            }
            let (x, y, w, h) = levels[0].rect;
            let mut menu = Node::new(Role::Menu);
            menu.set_bounds(rect(x, y, w, h));
            menu.set_children(ids[0].iter().map(|&(_, id)| id).collect::<Vec<_>>());
            nodes.push((MENU, menu));
            root_children.push(MENU);
            // Nothing highlighted yet (freshly opened by the mouse): focus the
            // menu itself rather than leaving it on the window behind it.
            if focus == ROOT {
                focus = MENU;
            }
        }

        // The open tool panel: the form's nodes splice under a labeled Group at
        // the panel's own rectangle. Group rather than Dialog — the panel floats
        // inside the window and cannot be alt-tabbed to, so the window semantics
        // a Dialog carries would be a lie. While it is open it is the one
        // interactive surface; the menu cannot open on top of it (input routing
        // sees to that), so the menu's focus, if somehow present, still wins.
        if let Some(tool) = &snap.tool {
            let mut built = crate::ui::form::a11y::tree::nodes_for(tool, TOOL_FORM_BASE);
            for (id, action, form_act) in built.actions {
                actions.push((id, action, MainAct::Tool(form_act)));
            }
            nodes.append(&mut built.nodes);
            let mut panel = Node::new(Role::Group);
            panel.set_label(tool.title.clone());
            let r = tool.panel;
            panel.set_bounds(rect(r.x, r.y, r.w, r.h));
            panel.set_children(built.top);
            nodes.push((PANEL, panel));
            root_children.push(PANEL);
            if focus == ROOT {
                if let Some(id) = built.focus {
                    focus = id;
                }
            }
        }

        // The welcome card in the empty window: a labeled group with the card's
        // text as static labels and every hit-testable target as a button. The
        // card is mouse-driven — the keyboard reaches the same actions through
        // shortcuts — so the buttons advertise clicks but never focus. Text
        // lines carry no bounds: the layout records their origin but not their
        // width, and an honest unknown beats an invented rectangle.
        if let Some(w) = &snap.welcome {
            fn text_node(
                id_counter: &mut u64,
                line: &super::WelcomeLine,
            ) -> Option<(NodeId, Node)> {
                if line.text.trim().is_empty() {
                    return None;
                }
                let id = NodeId(*id_counter);
                *id_counter += 1;
                let mut node = Node::new(Role::Label);
                // Same value-not-label rule as the form tree — see there.
                node.set_value(line.text.clone());
                Some((id, node))
            }
            let mut next = FIRST_WELCOME;
            let mut children = Vec::new();
            let mut push_button = |nodes: &mut Vec<(NodeId, Node)>,
                                   children: &mut Vec<NodeId>,
                                   next: &mut u64,
                                   r: (i32, i32, i32, i32),
                                   label: String,
                                   act: MainAct| {
                let id = NodeId(*next);
                *next += 1;
                let mut node = Node::new(Role::Button);
                node.set_label(label);
                node.set_bounds(rect(r.0, r.1, r.2, r.3));
                if !inert {
                    node.add_action(A11yAction::Click);
                    actions.push((id, A11yAction::Click, act));
                }
                nodes.push((id, node));
                children.push(id);
            };
            let push_text = |line: &super::WelcomeLine,
                             nodes: &mut Vec<(NodeId, Node)>,
                             children: &mut Vec<NodeId>,
                             next: &mut u64| {
                if let Some((id, node)) = text_node(next, line) {
                    nodes.push((id, node));
                    children.push(id);
                }
            };
            push_text(&w.title, &mut nodes, &mut children, &mut next);
            for line in &w.lead {
                push_text(line, &mut nodes, &mut children, &mut next);
            }
            push_button(
                &mut nodes,
                &mut children,
                &mut next,
                w.open.0,
                w.open.1.clone(),
                MainAct::App(Action::Open),
            );
            if let Some(preset) = &w.preset {
                for line in &preset.caption {
                    push_text(line, &mut nodes, &mut children, &mut next);
                }
                for (r, name, desc, pick) in [
                    (
                        preset.general.0,
                        &preset.general.1,
                        &preset.general.2,
                        crate::keymap::Preset::General,
                    ),
                    (
                        preset.vieas.0,
                        &preset.vieas.1,
                        &preset.vieas.2,
                        crate::keymap::Preset::Vieas,
                    ),
                ] {
                    let label = if desc.is_empty() {
                        name.clone()
                    } else {
                        format!("{name} — {desc}")
                    };
                    push_button(
                        &mut nodes,
                        &mut children,
                        &mut next,
                        r,
                        label,
                        MainAct::Welcome(super::WelcomeAct::PickPreset(pick)),
                    );
                }
            }
            if let Some(recents) = &w.recents {
                push_text(&recents.title, &mut nodes, &mut children, &mut next);
                for (k, (r, label)) in recents.rows.iter().enumerate() {
                    push_button(
                        &mut nodes,
                        &mut children,
                        &mut next,
                        *r,
                        label.clone(),
                        MainAct::Welcome(super::WelcomeAct::OpenRecent(k)),
                    );
                }
                push_button(
                    &mut nodes,
                    &mut children,
                    &mut next,
                    recents.clear.0,
                    recents.clear.1.clone(),
                    MainAct::Welcome(super::WelcomeAct::ClearRecent),
                );
            }
            for line in &w.tips {
                push_text(line, &mut nodes, &mut children, &mut next);
            }
            let mut group = Node::new(Role::Group);
            group.set_label(w.title.text.clone());
            group.set_bounds(rect(w.rect.0, w.rect.1, w.rect.2, w.rect.3));
            group.set_children(children);
            nodes.push((WELCOME, group));
            root_children.push(WELCOME);
        }

        // The gallery wall: a DataGrid of the visible cells. Virtualization is
        // not a shortcut but the truth — the paint loop itself draws exactly
        // these, and the position-in-set metadata says where in the whole each
        // one sits. Cells always carry their selected state (true or false —
        // the ListBoxOption lesson: an unset state reads as "no pattern", and
        // GridCell carries SelectionItem unconditionally). The cursor cell is
        // the tree focus: the arrows belong to the wall while it is open.
        if let Some(g) = &snap.gallery {
            let mut cell_ids = Vec::new();
            for cell in &g.cells {
                let id = NodeId(FIRST_GALLERY_CELL + cell.index as u64);
                let mut node = Node::new(Role::GridCell);
                node.set_label(cell.name.clone());
                let (x, y, w, h) = cell.rect;
                node.set_bounds(rect(x, y, w, h));
                // Always false, never the marks: UIA conflates activation into
                // selection — Select() fires Click only when the state flips, so
                // a cell that reads selected can never be opened through it (and
                // the cursor picture starts marked, i.e. exactly the cell that
                // matters most). Selection here means "picked to view", a
                // transient the activation consumes; the batch marks are a
                // keyboard concept the tree cannot honestly operate (their count
                // still reads in the footer status).
                node.set_selected(false);
                // Zero-based by accesskit's own convention (the adapters rebase);
                // the set's size goes on the container, where the consumers look.
                node.set_position_in_set(cell.index);
                node.set_row_index(cell.row);
                node.set_column_index(cell.col);
                if !inert {
                    node.add_action(A11yAction::Click);
                    actions.push((
                        id,
                        A11yAction::Click,
                        MainAct::Gallery(super::GalleryAct::Open(cell.index)),
                    ));
                    node.add_action(A11yAction::Focus);
                    actions.push((
                        id,
                        A11yAction::Focus,
                        MainAct::Gallery(super::GalleryAct::FocusCell(cell.index)),
                    ));
                    node.add_action(A11yAction::ScrollIntoView);
                    actions.push((
                        id,
                        A11yAction::ScrollIntoView,
                        MainAct::Gallery(super::GalleryAct::RevealCell(cell.index)),
                    ));
                }
                if cell.cursor && focus == ROOT {
                    focus = id;
                }
                nodes.push((id, node));
                cell_ids.push(id);
            }
            let mut grid = Node::new(Role::Grid);
            grid.set_label(g.title.clone());
            grid.set_bounds(rect(0, 0, snap.w, g.view_h));
            grid.set_row_count(g.count.div_ceil(g.cols.max(1)));
            grid.set_column_count(g.cols);
            grid.set_size_of_set(g.count);
            grid.set_children(cell_ids);
            if g.scrollable && !inert {
                grid.add_action(A11yAction::ScrollDown);
                actions.push((
                    GRID,
                    A11yAction::ScrollDown,
                    MainAct::Gallery(super::GalleryAct::ScrollDown),
                ));
                grid.add_action(A11yAction::ScrollUp);
                actions.push((
                    GRID,
                    A11yAction::ScrollUp,
                    MainAct::Gallery(super::GalleryAct::ScrollUp),
                ));
            }
            nodes.push((GRID, grid));
            root_children.push(GRID);
            // The cursor scrolled out of the viewport (wheeling leaves it
            // behind): the wall itself is where the keyboard still is.
            if focus == ROOT {
                focus = GRID;
            }

            // The footer strip: name, detail and position read as one status —
            // the same shape as the viewer's own status bar.
            let mut text = g.footer_left.clone();
            for part in [&g.footer_detail, &g.footer_right] {
                if !part.is_empty() {
                    if !text.is_empty() {
                        text.push(' ');
                    }
                    text.push_str(part);
                }
            }
            if !text.is_empty() {
                let mut footer = Node::new(Role::Status);
                footer.set_label(text);
                footer.set_bounds(rect(0, g.view_h, snap.w, g.footer_h));
                nodes.push((GALLERY_FOOTER, footer));
                root_children.push(GALLERY_FOOTER);
            }
        }

        // The thumbnail strip: a single-choice list of the visible cells.
        // Selection here needs none of the gallery's careful neutrality —
        // choosing a cell IS going to that picture, so `selected` honestly is
        // "the picture on screen": every Select() on another cell flips its
        // state, the click fires, and the jump happens (no cell can ever be
        // stuck selected-but-unopenable). The state is set on every cell,
        // always — the ListBoxOption lesson: an unset one reads as "no
        // pattern at all". The focus never lands here: the arrows belong to
        // the picture, not the strip, so the root keeps it — paging moves the
        // selection, and that migration is what a screen reader user hears.
        if let Some(strip) = &snap.strip {
            let mut cell_ids = Vec::new();
            for cell in &strip.cells {
                let id = NodeId(FIRST_STRIP_CELL + cell.index as u64);
                let mut node = Node::new(Role::ListBoxOption);
                node.set_label(cell.name.clone());
                let (x, y, w, h) = cell.rect;
                node.set_bounds(rect(x, y, w, h));
                node.set_selected(cell.current);
                // Zero-based by accesskit's own convention (the adapters
                // rebase); the set's size goes on the container, where the
                // consumers look.
                node.set_position_in_set(cell.index);
                if !inert {
                    node.add_action(A11yAction::Click);
                    actions.push((
                        id,
                        A11yAction::Click,
                        MainAct::Strip(super::StripAct::Jump(cell.index)),
                    ));
                }
                nodes.push((id, node));
                cell_ids.push(id);
            }
            let mut list = Node::new(Role::ListBox);
            list.set_label(strip.title.clone());
            let (x, y, w, h) = strip.rect;
            list.set_bounds(rect(x, y, w, h));
            list.set_size_of_set(strip.count);
            list.set_children(cell_ids);
            nodes.push((STRIP, list));
            root_children.push(STRIP);
        }

        // The active modal dialog: blocks everything beneath it and owns focus.
        if let Some(m) = &snap.modal {
            let mut kids = Vec::new();
            if !m.body.is_empty() {
                let mut body = Node::new(Role::Label);
                body.set_value(m.body.clone());
                nodes.push((MODAL_BODY, body));
                kids.push(MODAL_BODY);
            }
            let focused_idx = m.focus.min(m.buttons.len().saturating_sub(1));
            let mut modal_focus = MODAL;
            for (i, b) in m.buttons.iter().enumerate() {
                let id = NodeId(FIRST_MODAL_BUTTON + i as u64);
                let mut btn = Node::new(Role::Button);
                btn.set_label(b.name.clone());
                let (x, y, w, h) = b.rect;
                btn.set_bounds(rect(x, y, w, h));
                btn.add_action(A11yAction::Click);
                actions.push((
                    id,
                    A11yAction::Click,
                    MainAct::Modal(super::ModalAct::Click(i)),
                ));
                btn.add_action(A11yAction::Focus);
                actions.push((
                    id,
                    A11yAction::Focus,
                    MainAct::Modal(super::ModalAct::Focus(i)),
                ));
                if i == focused_idx {
                    modal_focus = id;
                }
                nodes.push((id, btn));
                kids.push(id);
            }
            let mut dialog = Node::new(Role::Dialog);
            dialog.set_label(m.title.clone());
            let (x, y, w, h) = m.rect;
            dialog.set_bounds(rect(x, y, w, h));
            dialog.set_modal();
            dialog.set_children(kids);
            nodes.push((MODAL, dialog));
            root_children.push(MODAL);
            focus = modal_focus;
        }

        root.set_children(root_children);
        nodes.push((ROOT, root));

        Built {
            update: TreeUpdate {
                nodes,
                tree: Some(TreeInfo::new(ROOT)),
                tree_id: TreeId::ROOT,
                focus,
            },
            actions,
        }
    }
}

/// Tree builder for the main window, uniformly named on every build so the
/// unconditional call sites can pass it to `Host::new`. Where the construction
/// half is gated out the host is a no-op stub that never invokes the builder —
/// the fallback body is genuinely unreachable.
#[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
pub fn build_main(snap: &Snapshot) -> BuiltTree<MainAct> {
    tree::build(snap)
}

/// The fallback: no construction half on this build — even the return type does
/// not exist here. The stub host never invokes the builder it is handed (its
/// `sync` does nothing) and takes it as an unconstrained type, so this placeholder
/// only exists to keep the unconditional call sites uniform.
#[cfg(not(all(feature = "a11y", any(windows, target_os = "macos"))))]
pub fn build_main(_snap: &Snapshot) {}

/// The stateful half: the platform adapter plus change detection. Real on
/// Windows and macOS, a no-op stub elsewhere (Linux does not link the platform
/// adapters; keeping the type present saves conditional compilation at every
/// call site).
#[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
pub use host_impl::Host;

#[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
mod host_impl {
    use super::BuiltTree;
    use accesskit::NodeId;
    use accesskit_winit::Adapter;
    use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
    use winit::window::Window;

    /// One window's accessibility host. Generic over the snapshot type `S` (what
    /// the tree is built from — the main window's chrome summary, the settings
    /// window's form extraction) and the action type `A` the tree's nodes map to.
    pub struct Host<S, A> {
        adapter: Adapter,
        /// Pure tree construction for this window, fixed at creation.
        build: fn(&S) -> BuiltTree<A>,
        /// The snapshot the current tree was built from; `None` before the first push.
        last: Option<S>,
        /// Node-id → action lookup of the current tree.
        actions: Vec<(NodeId, accesskit::Action, A)>,
        /// A client asked for the initial tree; rebuilt and pushed as soon as a
        /// snapshot is at hand (it almost always is, redrew at least once).
        wants_initial: bool,
    }

    impl<S: Clone + PartialEq, A: Copy> Host<S, A> {
        /// Must be created before the window is first shown.
        pub fn new<T: From<accesskit_winit::Event> + Send + 'static>(
            el: &ActiveEventLoop,
            window: &Window,
            proxy: EventLoopProxy<T>,
            build: fn(&S) -> BuiltTree<A>,
        ) -> Self {
            Host {
                adapter: Adapter::with_event_loop_proxy(el, window, proxy),
                build,
                last: None,
                actions: Vec::new(),
                wants_initial: false,
            }
        }

        /// Forward a window event; the adapter uses them for focus and visibility tracking.
        pub fn process_event(&mut self, window: &Window, event: &winit::event::WindowEvent) {
            self.adapter.process_event(window, event);
        }

        /// Push the tree if the snapshot differs from what the tree currently says.
        pub fn sync(&mut self, snap: S) {
            let changed = self.last.as_ref() != Some(&snap);
            if !changed && !self.wants_initial {
                return;
            }
            let built = (self.build)(&snap);
            self.actions = built.actions;
            self.last = Some(snap);
            self.wants_initial = false;
            let update = built.update;
            self.adapter.update_if_active(|| update);
        }

        /// A client connected and asked for the tree: push it again, even if unchanged.
        pub fn initial_tree_requested(&mut self) {
            self.wants_initial = true;
            if let Some(snap) = self.last.clone() {
                self.sync(snap);
            }
        }

        /// An action request came in: the pikna action it maps to, if any.
        /// Keyed by the node and the action type together — one node can offer
        /// several actions, and each answers exactly one request type.
        pub fn action_for(&self, target: NodeId, action: accesskit::Action) -> Option<A> {
            self.actions
                .iter()
                .find(|(id, a, _)| *id == target && *a == action)
                .map(|(_, _, act)| *act)
        }

        /// The client went away: forget the pushed state so the next client gets a fresh tree.
        pub fn deactivated(&mut self) {
            self.last = None;
        }
    }
}

#[cfg(not(all(feature = "a11y", any(windows, target_os = "macos"))))]
mod host_stub {
    use std::marker::PhantomData;

    /// No-op stand-in: the platform adapters are not linked here. Only the methods
    /// the call sites use unconditionally exist — the event-handling ones are behind
    /// the same cfg as the event variant that would call them.
    pub struct Host<S, A> {
        never: PhantomData<(S, A)>,
    }

    impl<S, A> Host<S, A> {
        /// Same shape as the real constructor; nothing is created. The `From` bound the
        /// real one needs is deliberately absent — the event type does not exist here —
        /// and the builder is an unconstrained type for the same reason (`BuiltTree`
        /// is gated out); the active platforms type-check it properly.
        pub fn new<T, F>(
            _el: &winit::event_loop::ActiveEventLoop,
            _window: &winit::window::Window,
            _proxy: winit::event_loop::EventLoopProxy<T>,
            _build: F,
        ) -> Self {
            Host { never: PhantomData }
        }

        pub fn process_event(
            &mut self,
            _window: &winit::window::Window,
            _event: &winit::event::WindowEvent,
        ) {
        }

        pub fn sync(&mut self, _snap: S) {}
    }
}

#[cfg(not(all(feature = "a11y", any(windows, target_os = "macos"))))]
pub use host_stub::Host;

#[cfg(all(test, feature = "a11y", any(windows, target_os = "macos")))]
mod tests;
