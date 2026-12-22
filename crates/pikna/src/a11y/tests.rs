use super::tree::*;
use super::{button_name, ButtonSpec, Snapshot};
use crate::ui::toolbar::{Action, Face};
use accesskit::{Action as A11yAction, Node, NodeId, Role, TreeInfo};

fn spec(action: Action, name: &str, x: i32, w: i32) -> ButtonSpec {
    ButtonSpec {
        action,
        name: name.into(),
        x,
        w,
        enabled: true,
    }
}

fn snap() -> Snapshot {
    Snapshot {
        title: "pic.png (1/1) [100×80] - pikna".into(),
        toolbar: vec![
            spec(Action::Prev, "上一张", 0, 40),
            spec(Action::Next, "下一张", 40, 40),
        ],
        bar_h: 34,
        canvas_alt: Some("pic.png 100×80".into()),
        canvas_rect: (0, 0, 800, 600),
        status: None,
        status_rect: (0, 566, 800, 34),
    }
}

fn node(built: &Built, id: u64) -> &Node {
    &built
        .update
        .nodes
        .iter()
        .find(|(nid, _)| *nid == NodeId(id))
        .unwrap_or_else(|| panic!("node {id} exists"))
        .1
}

#[test]
fn root_is_window_titled_like_the_window() {
    let built = build(&snap());
    let root = node(&built, 1);
    assert_eq!(root.role(), Role::Window);
    assert_eq!(root.label(), Some("pic.png (1/1) [100×80] - pikna"));
    assert_eq!(
        built.update.focus,
        NodeId(1),
        "keyboard input is global: focus stays on the root"
    );
    assert_eq!(built.update.tree, Some(TreeInfo::new(NodeId(1))));
}

#[test]
fn toolbar_buttons_carry_names_bounds_and_click() {
    let built = build(&snap());
    let bar = node(&built, 3);
    assert_eq!(bar.role(), Role::Toolbar);
    let first = node(&built, 100);
    assert_eq!(first.role(), Role::Button);
    assert_eq!(first.label(), Some("上一张"));
    assert!(first.supports_action(A11yAction::Click));
    let b = first.bounds().unwrap();
    assert_eq!((b.x0, b.y0, b.x1, b.y1), (0.0, 0.0, 40.0, 34.0));
    let second = node(&built, 101);
    assert_eq!((second.bounds().unwrap().x0), 40.0);
}

#[test]
fn disabled_button_has_no_click_and_is_marked() {
    let mut s = snap();
    s.toolbar[0].enabled = false;
    let built = build(&s);
    let first = node(&built, 100);
    assert!(first.is_disabled());
    assert!(!first.supports_action(A11yAction::Click));
    assert!(
        !built.actions.iter().any(|(_, _, a)| *a == Action::Prev),
        "a disabled button must not be invocable through the tree either"
    );
    assert!(built.actions.iter().any(|(_, _, a)| *a == Action::Next));
}

#[test]
fn hidden_toolbar_leaves_no_trace() {
    let mut s = snap();
    s.toolbar.clear();
    let built = build(&s);
    assert!(built.update.nodes.iter().all(|(id, _)| *id != NodeId(3)));
    assert!(built.actions.is_empty());
    // The root no longer lists the toolbar as a child.
    let root = node(&built, 1);
    let kids = root.children();
    assert!(!kids.contains(&NodeId(3)));
    assert!(kids.contains(&NodeId(2)), "canvas stays");
}

#[test]
fn canvas_is_the_picture_with_alt_text() {
    let built = build(&snap());
    let canvas = node(&built, 2);
    assert_eq!(canvas.role(), Role::Image);
    assert_eq!(canvas.label(), Some("pic.png 100×80"));
}

#[test]
fn empty_window_has_no_canvas() {
    let mut s = snap();
    s.canvas_alt = None;
    let built = build(&s);
    assert!(built.update.nodes.iter().all(|(id, _)| *id != NodeId(2)));
}

#[test]
fn status_bar_joins_both_halves() {
    let mut s = snap();
    s.status = Some(("已保存".into(), "已修改 · 撤销 2".into()));
    let built = build(&s);
    let status = node(&built, 4);
    assert_eq!(status.role(), Role::Status);
    assert_eq!(status.label(), Some("已保存 已修改 · 撤销 2"));
}

#[test]
fn every_node_is_reachable_from_the_root() {
    // AccessKit requires every node in an update to be the root or a child of
    // another node in the tree; orphans are a protocol error.
    let built = build(&snap());
    let root = node(&built, 1);
    let mut reachable: Vec<NodeId> = root.children().to_vec();
    reachable.push(NodeId(1));
    // Toolbar children are reachable through the toolbar.
    let bar = node(&built, 3);
    reachable.extend(bar.children().iter().copied());
    for (id, _) in &built.update.nodes {
        assert!(reachable.contains(id), "node {:?} reachable", id);
    }
}

#[test]
fn button_names_for_icon_faces_are_the_menu_words() {
    // Icon buttons must not be nameless; the words are the popup menu's, already translated.
    for action in [
        Action::Prev,
        Action::Next,
        Action::ZoomOut,
        Action::ZoomIn,
        Action::Fit,
        Action::Open,
        Action::Save,
        Action::EditView,
        Action::Info,
        Action::Minimize,
        Action::Fullscreen,
        Action::Close,
        Action::Undo,
        Action::Redo,
    ] {
        let face = crate::ui::toolbar::Face::Icon(crate::ui::icons::Icon::Prev);
        assert!(
            button_name(action, face).is_some(),
            "icon-faced {action:?} has an accessible name"
        );
    }
}

#[test]
fn label_faces_use_their_own_text() {
    use crate::i18n::n_;
    let face = Face::Label(n_("对比"));
    assert_eq!(button_name(Action::Compare, face).as_deref(), Some("对比"));
}
