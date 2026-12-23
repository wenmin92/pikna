//! The pin window's accessibility tree (Issue #35): what a pinned picture says
//! about itself. A pin is a borderless always-on-top window holding exactly one
//! image — there is no chrome, no button, nothing clickable, so the tree is
//! deliberately small: the window, and the picture with its identity as alt
//! text. The honesty discipline is the same as the main window's — the tree
//! says exactly what is on screen, no more.
//!
//! The type half compiles everywhere; the construction half only where a
//! platform adapter exists (Windows and macOS with the `a11y` feature), same
//! split as [`crate::a11y`].

/// What the tree says about one pin window, compared as a whole for change
/// detection. Everything in it is derived at extraction; the window size is
/// not here because the tree never reports it (the borderless window IS the
/// picture — the image node's bounds cover it entirely, and they are the
/// window's bounds by construction).
#[derive(Clone, Debug, PartialEq)]
pub struct PinSnap {
    /// The window's title — a file name or a description of the pixels'
    /// origin (a clipboard grab, a cropped range). The one piece of identity
    /// a pin always has.
    pub title: String,
    /// The bitmap's natural dimensions, rotation included — rotating a pin
    /// swaps them, and the tree must follow.
    pub w: usize,
    pub h: usize,
}

#[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
use crate::a11y::{a11y_rect, BuiltTree};
#[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
use accesskit::{Node, NodeId, Role};

#[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
const IMAGE: NodeId = NodeId(2);
#[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
const ROOT: NodeId = NodeId(1);

/// The construction half: a window node named by the pin's title, holding the
/// picture. The picture is the focus — the pin has no controls, and the keys
/// (zoom, opacity, Esc) answer wherever inside the window the focus is read.
/// There are no actions to register: nothing in a pin is clickable in the
/// accessibility sense, so the action type of this tree is `()` and the
/// registry stays empty by construction.
#[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
pub fn build(snap: &PinSnap) -> BuiltTree<()> {
    let mut image = Node::new(Role::Image);
    image.set_label(format!("{} {}×{}", snap.title, snap.w, snap.h));
    // The picture fills the borderless window completely; the exact size does
    // not matter for reading, and reporting the natural size keeps the bounds
    // honest in proportion (the window is the picture times the zoom).
    image.set_bounds(a11y_rect(0, 0, snap.w as i32, snap.h as i32));

    let mut root = Node::new(Role::Window);
    root.set_label(snap.title.clone());
    root.set_children(vec![IMAGE]);

    let nodes = vec![(ROOT, root), (IMAGE, image)];
    BuiltTree {
        update: accesskit::TreeUpdate {
            nodes,
            tree: Some(accesskit::TreeInfo::new(ROOT)),
            tree_id: accesskit::TreeId::ROOT,
            focus: IMAGE,
        },
        actions: Vec::new(),
    }
}

/// The fallback: no construction half on this build — even the return type
/// does not exist here (same discipline as [`crate::a11y::build_main`]).
#[cfg(not(all(feature = "a11y", any(windows, target_os = "macos"))))]
pub fn build(_snap: &PinSnap) {}

#[cfg(all(test, feature = "a11y", any(windows, target_os = "macos")))]
mod tests {
    use super::*;

    fn snap() -> PinSnap {
        PinSnap {
            title: "截图.png".to_string(),
            w: 40,
            h: 30,
        }
    }

    fn node(built: &BuiltTree<()>, id: u64) -> &Node {
        &built
            .update
            .nodes
            .iter()
            .find(|(nid, _)| *nid == NodeId(id))
            .unwrap_or_else(|| panic!("node {id} exists"))
            .1
    }

    #[test]
    fn the_window_is_named_by_the_pin_title() {
        let built = build(&snap());
        let root = node(&built, 1);
        assert_eq!(root.role(), Role::Window);
        assert_eq!(root.label(), Some("截图.png"));
    }

    #[test]
    fn the_picture_carries_identity_and_dimensions_as_alt() {
        let built = build(&snap());
        let image = node(&built, 2);
        assert_eq!(image.role(), Role::Image);
        assert_eq!(image.label(), Some("截图.png 40×30"));
        // Rotation swaps the dimensions, and the tree follows.
        let mut rotated = snap();
        rotated.w = 30;
        rotated.h = 40;
        let built = build(&rotated);
        assert_eq!(node(&built, 2).label(), Some("截图.png 30×40"));
    }

    #[test]
    fn the_picture_is_the_focus_and_the_window_its_parent() {
        let built = build(&snap());
        assert_eq!(built.update.focus, NodeId(2));
        let root = node(&built, 1);
        assert_eq!(root.children(), &[NodeId(2)]);
    }

    #[test]
    fn a_pin_advertises_no_actions() {
        // Nothing in a pin is clickable in the accessibility sense: the
        // registry is empty by construction, and no request can resolve.
        let built = build(&snap());
        assert!(built.actions.is_empty());
    }
}
