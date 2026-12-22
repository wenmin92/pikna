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

/// Everything the tree is built from. Compared as a whole to decide whether the
/// tree changed since the last push — derive `PartialEq` is the change detection.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    /// Window title; doubles as the root node's name.
    pub title: String,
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

    use super::{a11y_rect as rect, BuiltTree, Snapshot};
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

    /// The step-1 tree's `BuiltTree` instantiation, under its original short name.
    pub type Built = BuiltTree<Action>;

    /// Build the full tree for a snapshot. The focus is always the root: keyboard
    /// input in pikna is global (hotkeys), there is no intra-window focus travel —
    /// pretending buttons could be focused would promise a keyboard interaction that
    /// does not exist.
    pub fn build(snap: &Snapshot) -> Built {
        let mut nodes = Vec::new();
        let mut actions = Vec::new();
        let mut root_children = Vec::new();

        if !snap.toolbar.is_empty() {
            let mut toolbar = Node::new(Role::Toolbar);
            let mut kids = Vec::new();
            for (i, b) in snap.toolbar.iter().enumerate() {
                let id = NodeId(FIRST_BUTTON + i as u64);
                let mut node = Node::new(Role::Button);
                node.set_label(b.name.clone());
                node.set_bounds(rect(b.x, 0, b.w, snap.bar_h));
                if b.enabled {
                    node.add_action(A11yAction::Click);
                    actions.push((id, A11yAction::Click, b.action));
                } else {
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

        root.set_children(root_children);
        nodes.push((ROOT, root));

        Built {
            update: TreeUpdate {
                nodes,
                tree: Some(TreeInfo::new(ROOT)),
                tree_id: TreeId::ROOT,
                focus: ROOT,
            },
            actions,
        }
    }

    /// Whether an incoming action should invoke what it targets. Only Click does:
    /// UIA clients routinely send Focus before interacting, and treating that as
    /// activation would fire the action twice (once on Focus, once on Click — two
    /// "next image" in a row look like nothing happened at all).
    pub fn invokes(action: &A11yAction) -> bool {
        *action == A11yAction::Click
    }
}

/// Tree builder for the main window, uniformly named on every build so the
/// unconditional call sites can pass it to `Host::new`. Where the construction
/// half is gated out the host is a no-op stub that never invokes the builder —
/// the fallback body is genuinely unreachable.
#[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
pub fn build_main(snap: &Snapshot) -> BuiltTree<Action> {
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
