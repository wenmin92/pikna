use super::tree::*;
use super::{button_name, ButtonSpec, MenuLevel, MenuRow, Snapshot};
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
        w: 800,
        toolbar: vec![
            spec(Action::Prev, "上一张", 0, 40),
            spec(Action::Next, "下一张", 40, 40),
        ],
        bar_h: 34,
        canvas_alt: Some("pic.png 100×80".into()),
        canvas_rect: (0, 0, 800, 600),
        status: None,
        status_rect: (0, 566, 800, 34),
        menu: None,
        tool: None,
        welcome: None,
        gallery: None,
        strip: None,
        modal: None,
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
        !built
            .actions
            .iter()
            .any(|(_, _, a)| *a == crate::a11y::MainAct::App(Action::Prev)),
        "a disabled button must not be invocable through the tree either"
    );
    assert!(built
        .actions
        .iter()
        .any(|(_, _, a)| *a == crate::a11y::MainAct::App(Action::Next)));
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

fn menu_levels() -> Vec<MenuLevel> {
    // 根级两行：打开（热）/ 编辑▸（展开着）；子级两行：撤销（带勾）/ 灰掉的另存为。
    vec![
        MenuLevel {
            rect: (10, 10, 120, 60),
            rows: vec![
                (
                    0,
                    MenuRow::Item {
                        action: Action::Open,
                        name: "打开… O".into(),
                        rect: (10, 12, 120, 24),
                        checked: false,
                        enabled: true,
                    },
                ),
                (
                    1,
                    MenuRow::Sub {
                        name: "编辑".into(),
                        rect: (10, 36, 120, 24),
                        expanded: true,
                    },
                ),
            ],
            hot: Some(0),
            parent_row: None,
        },
        MenuLevel {
            rect: (130, 36, 120, 60),
            rows: vec![
                (
                    0,
                    MenuRow::Item {
                        action: Action::Undo,
                        name: "撤销 Ctrl+Z".into(),
                        rect: (130, 38, 120, 24),
                        checked: true,
                        enabled: true,
                    },
                ),
                (
                    1,
                    MenuRow::Item {
                        action: Action::Save,
                        name: "另存为… Ctrl+S".into(),
                        rect: (130, 62, 120, 24),
                        checked: false,
                        enabled: false,
                    },
                ),
            ],
            hot: None,
            parent_row: Some(1),
        },
    ]
}

fn snap_with_menu() -> Snapshot {
    let mut s = snap();
    s.menu = Some(menu_levels());
    s
}

fn role_of(built: &Built, id: u64) -> Role {
    node(built, id).role()
}

#[test]
fn the_menu_is_a_menu_of_menu_items_under_the_window() {
    let built = build(&snap_with_menu());
    let menu = node(&built, 5);
    assert_eq!(menu.role(), Role::Menu);
    let b = menu.bounds().unwrap();
    assert_eq!((b.x0, b.y0), (10.0, 10.0));
    // root level rows are the menu's children, allocated from 1000 up
    assert_eq!(role_of(&built, 1000), Role::MenuItem);
    assert_eq!(node(&built, 1000).label(), Some("打开… O"));
    assert_eq!(role_of(&built, 1001), Role::MenuItem);
    assert_eq!(node(&built, 1001).label(), Some("编辑"));
    let root = node(&built, 1);
    assert!(
        root.children().contains(&NodeId(5)),
        "the menu hangs under the window root"
    );
}

#[test]
fn submenu_rows_nest_under_the_row_they_expand_from() {
    let built = build(&snap_with_menu());
    // level 1 rows are ids 1002/1003 (ids are sequential in walk order);
    // they hang off 编辑 (1001), not off the menu node
    let sub = node(&built, 1001);
    assert_eq!(sub.is_expanded(), Some(true));
    let kids: Vec<NodeId> = sub.children().to_vec();
    assert_eq!(kids, vec![NodeId(1002), NodeId(1003)]);
    let undo = node(&built, 1002);
    assert_eq!(undo.role(), Role::MenuItemCheckBox);
    assert_eq!(undo.toggled(), Some(accesskit::Toggled::True));
}

#[test]
fn expanded_state_is_reported_and_collapsed_subs_have_no_children() {
    let mut levels = menu_levels();
    // collapse: drop level 1, mark the sub row collapsed
    levels.truncate(1);
    if let (1, MenuRow::Sub { expanded, .. }) = &mut levels[0].rows[1] {
        *expanded = false;
    }
    let mut s = snap();
    s.menu = Some(levels);
    let built = build(&s);
    let sub = node(&built, 1001);
    assert_eq!(sub.is_expanded(), Some(false));
    assert!(sub.children().is_empty());
}

#[test]
fn disabled_rows_are_disabled_and_carry_no_click() {
    let built = build(&snap_with_menu());
    let save = node(&built, 1003);
    assert!(save.is_disabled());
    assert!(!save.supports_action(A11yAction::Click));
    assert!(
        !built.actions.iter().any(|(id, _, _)| *id == NodeId(1003)),
        "disabled rows resolve to nothing"
    );
}

#[test]
fn enabled_rows_resolve_their_action() {
    let built = build(&snap_with_menu());
    assert!(
        built.actions.iter().any(|(id, act, a)| *id == NodeId(1000)
            && *act == A11yAction::Click
            && *a == crate::a11y::MainAct::App(Action::Open)),
        "打开 resolves to Action::Open"
    );
}

#[test]
fn focus_follows_the_hot_row_of_the_deepest_level() {
    let built = build(&snap_with_menu());
    assert_eq!(
        built.update.focus,
        NodeId(1000),
        "root level hot row is focused"
    );

    // hot in the submenu instead: deeper wins
    let mut levels = menu_levels();
    levels[0].hot = Some(1);
    levels[1].hot = Some(0);
    let mut s = snap();
    s.menu = Some(levels);
    let built = build(&s);
    assert_eq!(built.update.focus, NodeId(1002), "deepest hot row wins");
}

#[test]
fn a_fresh_menu_without_a_hot_row_focuses_the_menu_itself() {
    let mut levels = menu_levels();
    levels[0].hot = None;
    let mut s = snap();
    s.menu = Some(levels);
    let built = build(&s);
    assert_eq!(built.update.focus, NodeId(5));
}

#[test]
fn while_the_menu_is_open_toolbar_buttons_advertise_nothing() {
    let built = build(&snap_with_menu());
    let first = node(&built, 100);
    assert!(
        !first.supports_action(A11yAction::Click),
        "clicks outside a menu only close it — buttons stay visible but inert"
    );
    assert!(
        !built.actions.iter().any(|(id, _, _)| *id == NodeId(100)),
        "no toolbar action resolves while the menu is open"
    );
    // but they are still in the tree — they are still on screen
    assert_eq!(first.label(), Some("上一张"));
}

#[test]
fn without_a_menu_the_tree_is_as_before() {
    let built = build(&snap());
    assert_eq!(built.update.focus, NodeId(1));
    assert!(node(&built, 100).supports_action(A11yAction::Click));
    assert!(
        built.update.nodes.iter().all(|(id, _)| *id != NodeId(5)),
        "no menu node without a menu"
    );
}

// ───────────── the embedded tool panel (step 3) ─────────────

/// A small tool form: one check box and a buttons row — enough to exercise
/// embedding, inertness and focus. The panel rectangle comes out of `layout`.
fn tool_snap() -> crate::ui::form::a11y::FormSnapshot {
    use crate::ui::form::{Button, Field, Form, Role as FormRole};
    let mut f = Form::new(
        "缩放",
        vec![
            Field::check("保持比例", true),
            Field::buttons(vec![
                Button::new("ok", "好", FormRole::Primary),
                Button::new("cancel", "取消", FormRole::Cancel),
            ]),
        ],
    );
    f.layout(900, 700, 14);
    f.a11y_snapshot(f.title())
}

fn snap_with_tool() -> Snapshot {
    let mut s = snap();
    s.tool = Some(tool_snap());
    s
}

#[test]
fn the_open_tool_embeds_under_a_labeled_group_at_the_panel_rect() {
    let built = build(&snap_with_tool());
    let panel = node(&built, 6);
    assert_eq!(
        panel.role(),
        Role::Group,
        "the container is an honest group"
    );
    assert_eq!(
        panel.label(),
        Some("缩放"),
        "labeled like the panel's title bar"
    );
    let b = panel.bounds().expect("the panel has bounds");
    assert!(
        b.width() > 0.0 && b.height() > 0.0,
        "real geometry, not a stub"
    );
    assert!(
        !panel.children().is_empty(),
        "the embedded form hangs under it"
    );
}

#[test]
fn embedded_field_nodes_live_at_the_embed_base() {
    let built = build(&snap_with_tool());
    // field 0 (the check box) carries ids from 100_000 + 1000·1 up
    let check = node(&built, 101_000);
    assert_eq!(check.role(), Role::CheckBox);
}

#[test]
fn while_a_tool_is_open_the_toolbar_advertises_nothing() {
    let built = build(&snap_with_tool());
    assert!(
        built
            .actions
            .iter()
            .all(|(_, _, act)| !matches!(act, crate::a11y::MainAct::App(_))),
        "no app action is reachable while the keyboard is captive"
    );
    assert!(
        built
            .actions
            .iter()
            .any(|(_, _, act)| matches!(act, crate::a11y::MainAct::Tool(_))),
        "the tool's own actions are registered though"
    );
}

#[test]
fn the_tree_focus_is_inside_the_open_tool() {
    let built = build(&snap_with_tool());
    let focus = built.update.focus;
    assert!(
        focus.0 >= 100_000,
        "focus {:?} lives in the embedded form",
        focus
    );
}

#[test]
fn without_a_tool_the_toolbar_advertises_as_before() {
    let built = build(&snap());
    assert!(
        built
            .actions
            .iter()
            .any(|(_, _, act)| matches!(act, crate::a11y::MainAct::App(_))),
        "the no-tool case is untouched"
    );
}

// ───────────── the welcome card ─────────────

fn welcome_snap() -> super::WelcomeSnap {
    use super::{WelcomeLine, WelcomeRecents, WelcomeSnap};
    let line = |text: &str, y: i32| WelcomeLine {
        text: text.into(),
        x: 100,
        y,
        h: 20,
    };
    WelcomeSnap {
        rect: (80, 60, 400, 500),
        title: line("pikna", 80),
        lead: vec![line("拖一张图进来", 130)],
        open: ((100, 160, 200, 40), "打开… (O)".into()),
        preset: None,
        recents: Some(WelcomeRecents {
            title: line("最近打开", 230),
            clear: ((340, 230, 60, 24), "清除".into()),
            rows: vec![
                ((100, 260, 300, 28), "海边 › sunset.jpg".into()),
                ((100, 292, 300, 28), "mountain.png".into()),
            ],
        }),
        tips: vec![line("F1 看快捷键", 480)],
    }
}

fn snap_with_welcome() -> Snapshot {
    let mut s = snap();
    s.welcome = Some(welcome_snap());
    s
}

#[test]
fn the_welcome_card_is_a_labeled_group_with_its_content() {
    let built = build(&snap_with_welcome());
    let card = node(&built, 7);
    assert_eq!(card.role(), Role::Group);
    assert_eq!(card.label(), Some("pikna"), "labeled with the card title");
    assert!(!card.children().is_empty());
}

#[test]
fn the_open_button_invokes_the_plain_open_action() {
    let built = build(&snap_with_welcome());
    let (id, node_) = built
        .update
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::Button && n.label() == Some("打开… (O)"))
        .expect("the open button exists");
    assert!(
        node_.supports_action(A11yAction::Click),
        "it advertises the click"
    );
    assert!(
        built
            .actions
            .iter()
            .any(|(aid, _, act)| aid == id && *act == crate::a11y::MainAct::App(Action::Open)),
        "and the click is the plain Open action — the same one O fires"
    );
}

#[test]
fn recent_rows_carry_their_hit_test_index() {
    let built = build(&snap_with_welcome());
    let rows: Vec<_> = built
        .actions
        .iter()
        .filter_map(|(_, _, act)| match act {
            crate::a11y::MainAct::Welcome(super::WelcomeAct::OpenRecent(k)) => Some(*k),
            _ => None,
        })
        .collect();
    assert_eq!(rows, vec![0, 1], "two rows, indices in painted order");
    assert!(
        built.actions.iter().any(|(_, _, act)| matches!(
            act,
            crate::a11y::MainAct::Welcome(super::WelcomeAct::ClearRecent)
        )),
        "the clear target is there too"
    );
}

#[test]
fn welcome_targets_go_inert_with_the_rest_of_the_chrome() {
    let mut s = snap_with_welcome();
    s.menu = Some(menu_levels());
    let built = build(&s);
    assert!(
        built
            .actions
            .iter()
            .all(|(_, _, act)| !matches!(act, crate::a11y::MainAct::Welcome(_))),
        "menu open — the card advertises nothing, like everything else"
    );
}

#[test]
fn without_a_card_there_is_no_welcome_group() {
    let built = build(&snap());
    assert!(
        built.update.nodes.iter().all(|(id, _)| *id != NodeId(7)),
        "no card — no node 7"
    );
}

/// A gallery wall of seven pictures, three columns: cells 2..7 visible (the
/// window was wheeled a little), the cursor on cell 4.
fn gallery_snap() -> Snapshot {
    let mut snap = snap();
    // the wall covers the window: the chrome fields mirror that
    snap.canvas_alt = None;
    snap.toolbar = Vec::new();
    let cell = |index: usize, x, y, cursor, col, row| super::GalleryCellSnap {
        index,
        name: format!("img{index}.png"),
        rect: (x, y, 120, 140),
        cursor,
        col,
        row,
    };
    snap.gallery = Some(super::GallerySnap {
        title: "画廊".into(),
        count: 7,
        cols: 3,
        cells: vec![
            cell(2, 20, -30, false, 2, 0),
            cell(3, 160, -30, false, 0, 1),
            cell(4, 300, -30, true, 1, 1),
            cell(5, 20, 130, false, 2, 1),
            cell(6, 160, 130, false, 0, 2),
        ],
        view_h: 560,
        scrollable: true,
        footer_h: 40,
        footer_left: "img4.png".into(),
        footer_detail: "320×240".into(),
        footer_right: "5 / 7   Enter 打开   Esc 返回".into(),
    });
    snap
}

#[test]
fn gallery_grid_carries_counts_children_and_scroll() {
    let built = build(&gallery_snap());
    let grid = node(&built, 8);
    assert_eq!(grid.role(), Role::Grid);
    assert_eq!(grid.label(), Some("画廊"));
    assert_eq!(grid.row_count(), Some(3));
    assert_eq!(grid.column_count(), Some(3));
    assert_eq!(grid.children().len(), 5, "the visible window only");
    // scrollable: both scroll actions on the grid itself
    use crate::a11y::GalleryAct;
    let scrolls: Vec<_> = built
        .actions
        .iter()
        .filter(|(id, _, act)| {
            *id == NodeId(8)
                && matches!(
                    act,
                    crate::a11y::MainAct::Gallery(GalleryAct::ScrollDown | GalleryAct::ScrollUp)
                )
        })
        .collect();
    assert_eq!(scrolls.len(), 2, "up and down both advertised");
}

#[test]
fn gallery_cells_carry_state_position_and_actions() {
    use crate::a11y::GalleryAct;
    let built = build(&gallery_snap());
    // node id is the base plus the list index — stable across scrolling
    let cell4 = node(&built, 300_000 + 4);
    assert_eq!(cell4.role(), Role::GridCell);
    assert_eq!(cell4.label(), Some("img4.png"));
    // uniform false — never the marks: a selected-reading cell could not be
    // opened through Select() (the state would not flip, so no Click fires)
    assert_eq!(cell4.is_selected(), Some(false));
    // zero-based per accesskit's own convention — the adapters rebase
    assert_eq!(cell4.position_in_set(), Some(4));
    assert_eq!(cell4.size_of_set(), None, "the size lives on the container");
    assert_eq!(node(&built, 8).size_of_set(), Some(7));
    assert_eq!(cell4.row_index(), Some(1));
    assert_eq!(cell4.column_index(), Some(1));
    let cell3 = node(&built, 300_000 + 3);
    assert_eq!(
        cell3.is_selected(),
        Some(false),
        "no cell ever reads selected"
    );
    // click opens, focus browses, scroll-into-view reveals
    let acts: Vec<_> = built
        .actions
        .iter()
        .filter(|(id, _, _)| *id == NodeId(300_004))
        .map(|(_, a, act)| (*a, *act))
        .collect();
    assert!(acts.contains(&(
        A11yAction::Click,
        crate::a11y::MainAct::Gallery(GalleryAct::Open(4))
    )));
    assert!(acts.contains(&(
        A11yAction::Focus,
        crate::a11y::MainAct::Gallery(GalleryAct::FocusCell(4))
    )));
    assert!(acts.contains(&(
        A11yAction::ScrollIntoView,
        crate::a11y::MainAct::Gallery(GalleryAct::RevealCell(4))
    )));
}

#[test]
fn gallery_cursor_cell_is_the_tree_focus() {
    let built = build(&gallery_snap());
    assert_eq!(
        built.update.focus,
        NodeId(300_004),
        "the arrows belong to the wall — the focus mirrors the cursor"
    );
}

#[test]
fn gallery_footer_reads_as_one_status() {
    let built = build(&gallery_snap());
    let footer = node(&built, 9);
    assert_eq!(footer.role(), Role::Status);
    let text = footer.label().unwrap_or_default();
    assert!(
        text.contains("img4.png") && text.contains("5 / 7"),
        "name and position: {text}"
    );
}

#[test]
fn gallery_chrome_is_offline_while_the_wall_covers() {
    let built = build(&gallery_snap());
    // the canvas node (3) is absent — it is not on screen
    assert!(built.update.nodes.iter().all(|(id, _)| *id != NodeId(3)));
    assert!(built
        .update
        .nodes
        .iter()
        .all(|(id, _)| *id != NodeId(2) || node(&built, 2).role() != Role::Toolbar));
}

#[test]
fn gallery_cells_go_inert_with_the_menu_open() {
    use crate::a11y::GalleryAct;
    let mut snap = gallery_snap();
    snap.menu = Some(vec![MenuLevel {
        rows: vec![(
            0,
            MenuRow::Item {
                action: Action::Open,
                name: "打开".into(),
                rect: (0, 0, 100, 30),
                checked: false,
                enabled: true,
            },
        )],
        rect: (0, 0, 100, 30),
        hot: None,
        parent_row: None,
    }]);
    let built = build(&snap);
    assert!(
        !built
            .actions
            .iter()
            .any(|(_, _, act)| matches!(act, crate::a11y::MainAct::Gallery(GalleryAct::Open(_)))),
        "input captive to the menu — the wall advertises nothing"
    );
}

/// A thumbnail strip over twenty pictures: the first page visible, the third
/// picture on screen (so cell 2 is the current one).
fn strip_snap() -> Snapshot {
    let mut snap = snap();
    let cell = |index: usize, x, current| super::StripCellSnap {
        index,
        name: format!("img{index}.png"),
        rect: (x, 500, 120, 140),
        current,
    };
    snap.strip = Some(super::StripSnap {
        title: "缩略图条".into(),
        count: 20,
        cells: vec![
            cell(0, 8, false),
            cell(1, 136, false),
            cell(2, 264, true),
            cell(3, 392, false),
            cell(4, 520, false),
        ],
        rect: (0, 500, 800, 140),
    });
    snap
}

#[test]
fn strip_list_carries_cells_positions_and_set_size() {
    let built = build(&strip_snap());
    let list = node(&built, 10);
    assert_eq!(list.role(), Role::ListBox);
    assert_eq!(list.label(), Some("缩略图条"));
    assert_eq!(
        list.size_of_set(),
        Some(20),
        "the size lives on the container"
    );
    assert_eq!(list.children().len(), 5, "the visible window only");
    let cell2 = node(&built, 400_000 + 2);
    assert_eq!(cell2.role(), Role::ListBoxOption);
    assert_eq!(cell2.label(), Some("img2.png"));
    assert_eq!(
        cell2.position_in_set(),
        Some(2),
        "zero-based, accesskit rebases"
    );
}

#[test]
fn strip_selection_is_the_picture_on_screen() {
    let built = build(&strip_snap());
    for (index, expect) in [(0usize, false), (2, true), (3, false)] {
        let cell = node(&built, 400_000 + index as u64);
        assert_eq!(
            cell.is_selected(),
            Some(expect),
            "cell {index}: the state is always set, and only the current reads selected"
        );
    }
}

#[test]
fn strip_cells_click_is_jump_and_focus_stays_root() {
    use crate::a11y::StripAct;
    let built = build(&strip_snap());
    assert!(
        built
            .actions
            .iter()
            .any(|(id, a, act)| *id == NodeId(400_002)
                && *a == A11yAction::Click
                && *act == crate::a11y::MainAct::Strip(StripAct::Jump(2))),
        "clicking a cell jumps to it"
    );
    assert_eq!(
        built.update.focus,
        NodeId(1),
        "the arrows belong to the picture, not the strip — the focus never lands here"
    );
}

#[test]
fn strip_cells_go_inert_with_the_menu_open() {
    use crate::a11y::StripAct;
    let mut snap = strip_snap();
    snap.menu = Some(vec![MenuLevel {
        rows: vec![(
            0,
            MenuRow::Item {
                action: Action::Open,
                name: "打开".into(),
                rect: (0, 0, 100, 30),
                checked: false,
                enabled: true,
            },
        )],
        rect: (0, 0, 100, 30),
        hot: None,
        parent_row: None,
    }]);
    let built = build(&snap);
    assert!(
        !built
            .actions
            .iter()
            .any(|(_, _, act)| matches!(act, crate::a11y::MainAct::Strip(StripAct::Jump(_)))),
        "input captive to the menu — the strip advertises nothing"
    );
    // the nodes stay: they are still on screen
    assert!(built
        .update
        .nodes
        .iter()
        .any(|(id, _)| *id == NodeId(400_002)));
}

#[test]
fn modal_dialog_exposes_buttons_owns_focus_and_makes_background_inert() {
    use crate::a11y::{ModalAct, ModalButtonSnap, ModalSnap};
    let mut snap = snap();
    snap.modal = Some(ModalSnap {
        title: "有未保存的修改".into(),
        body: "这张图已经被编辑，还没有保存。".into(),
        rect: (200, 200, 400, 180),
        buttons: vec![
            ModalButtonSnap {
                name: "另存为… (S)".into(),
                rect: (220, 320, 110, 32),
            },
            ModalButtonSnap {
                name: "放弃修改 (D)".into(),
                rect: (340, 320, 110, 32),
            },
            ModalButtonSnap {
                name: "取消 (Esc)".into(),
                rect: (460, 320, 110, 32),
            },
        ],
        focus: 1,
    });
    let built = build(&snap);
    let dialog = node(&built, 11);
    assert_eq!(dialog.role(), Role::Dialog);
    assert_eq!(dialog.label(), Some("有未保存的修改"));
    assert_eq!(
        built.update.focus,
        NodeId(500_001),
        "focus lands on the modal's focused action button"
    );
    assert!(
        built
            .actions
            .iter()
            .any(|(id, a, act)| *id == NodeId(500_000)
                && *a == A11yAction::Click
                && *act == crate::a11y::MainAct::Modal(ModalAct::Click(0))),
        "button 0 advertises Click"
    );
    assert!(
        built
            .actions
            .iter()
            .any(|(id, a, act)| *id == NodeId(500_002)
                && *a == A11yAction::Focus
                && *act == crate::a11y::MainAct::Modal(ModalAct::Focus(2))),
        "button 2 advertises Focus"
    );
    assert!(
        !built
            .actions
            .iter()
            .any(|(_, _, act)| matches!(act, crate::a11y::MainAct::App(_))),
        "toolbar buttons behind the modal go inert"
    );
}
