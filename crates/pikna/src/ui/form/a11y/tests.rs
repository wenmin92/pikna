//! Tests for the form accessibility tree: extraction ([`Form::a11y_snapshot`])
//! and construction ([`build`]) — the same split the code has.

use super::super::{Button, Event, Field, Form, Item, Role};
use super::tree::build;
use super::{FormAct, KindSnap};
use accesskit::{Action as A11yAction, Node, NodeId, Role as A11yRole, Toggled};

/// One of everything a focus travels through: note, check, choice, list, input,
/// buttons — enough to exercise extraction, focus mapping and node geometry.
fn form_of_all() -> Form {
    let mut f = Form::new(
        "设置",
        vec![
            Field::text("说明"),
            Field::check("开机启动", true),
            Field::choice("主题", &["跟随系统", "深", "浅"], 1),
            Field::list_of(
                vec![
                    Item::heading("一组"),
                    Item::new("甲", "补充"),
                    Item::new("乙", ""),
                ],
                1,
                3,
            ),
            Field::input("名字", "初始", 40).with_hint("写在这"),
            Field::buttons(vec![
                Button::new("ok", "好", Role::Primary),
                Button::new("cancel", "取消", Role::Cancel),
            ]),
        ],
    );
    f.layout(900, 700, 14);
    f
}

fn node(built: &crate::a11y::BuiltTree<FormAct>, id: u64) -> &Node {
    &built
        .update
        .nodes
        .iter()
        .find(|(nid, _)| *nid == NodeId(id))
        .unwrap_or_else(|| panic!("node {id} exists"))
        .1
}

/// Field `i` carries ids from `1000*(i+1)` up; sub-parts add `1+k`.
fn field_id(i: usize) -> u64 {
    1000 * (i as u64 + 1)
}

fn sub_id(i: usize, k: usize) -> u64 {
    field_id(i) + 1 + k as u64
}

fn built_of(form: &Form) -> crate::a11y::BuiltTree<FormAct> {
    build(&form.a11y_snapshot("设置 - pikna"))
}

// ───────────── extraction ─────────────

#[test]
fn extraction_drops_layout_only_fields_and_keeps_indexes() {
    let mut f = Form::new(
        "t",
        vec![
            Field::text("一"),
            Field::Gap,
            Field::Rule,
            Field::check("开", false),
        ],
    );
    f.layout(900, 700, 14);
    let snap = f.a11y_snapshot("t");
    assert_eq!(snap.fields.len(), 2, "{:?}", snap.fields);
    assert_eq!(snap.fields[0].index, 0, "text keeps its form index");
    assert_eq!(
        snap.fields[1].index, 3,
        "gap/rule left no trace but index 3 is honest"
    );
}

#[test]
fn extraction_mirrors_values_and_geometry() {
    let f = form_of_all();
    let snap = f.a11y_snapshot("设置 - pikna");
    assert_eq!(snap.title, "设置 - pikna");
    // Check: field 1, on.
    let check = &snap.fields[1];
    assert_eq!(check.index, 1);
    match &check.kind {
        KindSnap::Check { label, on, control } => {
            assert_eq!(label, "开机启动");
            assert!(*on);
            assert!(control.w > 0 && control.h > 0, "control rect is real");
        }
        other => panic!("field 1 is a check: {other:?}"),
    }
    // List: heading + two items visible, item 1 selected, rows are inside the body.
    match &snap.fields[3].kind {
        KindSnap::List { items, body } => {
            assert_eq!(items.len(), 3);
            assert!(items[0].heading);
            assert!(!items[0].selected);
            assert!(items[1].selected);
            assert_eq!(items[1].name, "甲");
            assert_eq!(items[1].hint, "补充");
            assert!(items[0].rect.y < items[1].rect.y && items[1].rect.y < items[2].rect.y);
            assert!(
                items[0].rect.y >= body.y,
                "first visible row inside the body"
            );
        }
        other => panic!("field 3 is a list: {other:?}"),
    }
}

#[test]
fn extraction_shows_only_visible_list_rows() {
    let mut f = Form::new(
        "t",
        vec![Field::list_of(
            (0..20).map(|i| Item::new(&format!("项{i}"), "")).collect(),
            0,
            4,
        )],
    );
    f.layout(900, 700, 14);
    let snap = f.a11y_snapshot("t");
    match &snap.fields[0].kind {
        KindSnap::List { items, .. } => {
            assert_eq!(items.len(), 4, "only the visible window is exposed");
            assert_eq!(items[0].name, "项0");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn hidden_fields_are_absent_and_disabled_are_marked() {
    let mut f = form_of_all();
    f.set_field_hidden(1, true);
    f.set_field_enabled(2, false);
    let snap = f.a11y_snapshot("t");
    assert!(
        snap.fields.iter().all(|field| field.index != 1),
        "hidden check gone"
    );
    let choice = snap.fields.iter().find(|field| field.index == 2).unwrap();
    assert!(choice.disabled);
}

// ───────────── construction ─────────────

#[test]
fn root_is_window_titled_like_the_window() {
    let f = form_of_all();
    let built = built_of(&f);
    let root = node(&built, 1);
    assert_eq!(root.role(), A11yRole::Window);
    assert_eq!(root.label(), Some("设置 - pikna"));
}

#[test]
fn checkbox_reports_its_toggle() {
    let f = form_of_all();
    let built = built_of(&f);
    let check = node(&built, field_id(1));
    assert_eq!(check.role(), A11yRole::CheckBox);
    assert_eq!(check.label(), Some("开机启动"));
    assert_eq!(check.toggled(), Some(Toggled::True));
    assert!(check.supports_action(A11yAction::Focus));
    assert!(
        !check.supports_action(A11yAction::Click),
        "step 2a advertises nothing it cannot honor"
    );
}

#[test]
fn radio_group_exposes_options_with_selection() {
    let f = form_of_all();
    let built = built_of(&f);
    let group = node(&built, field_id(2));
    assert_eq!(group.role(), A11yRole::RadioGroup);
    assert_eq!(group.label(), Some("主题"));
    assert_eq!(group.children().len(), 3);
    let second = node(&built, sub_id(2, 1));
    assert_eq!(second.role(), A11yRole::RadioButton);
    assert_eq!(second.label(), Some("深"));
    assert_eq!(second.is_selected(), Some(true));
    let first = node(&built, sub_id(2, 0));
    assert_ne!(first.is_selected(), Some(true));
    // Geometry matches the layout: cells go left to right.
    let (b0, b1) = (first.bounds().unwrap(), second.bounds().unwrap());
    assert!(b0.x1 <= b1.x0, "cells ordered: {b0:?} {b1:?}");
}

#[test]
fn listbox_exposes_visible_options_and_headings_are_inert() {
    let f = form_of_all();
    let built = built_of(&f);
    let list = node(&built, field_id(3));
    assert_eq!(list.role(), A11yRole::ListBox);
    assert_eq!(list.children().len(), 3);
    let head = node(&built, sub_id(3, 0));
    assert!(head.is_disabled(), "a heading row is not an option");
    assert!(!head.supports_action(A11yAction::Focus));
    let selected = node(&built, sub_id(3, 1));
    assert_eq!(selected.role(), A11yRole::ListBoxOption);
    assert_eq!(selected.label(), Some("甲 补充"), "hint rides the name");
    assert_eq!(selected.is_selected(), Some(true));
    let plain = node(&built, sub_id(3, 2));
    assert_eq!(
        plain.label(),
        Some("乙"),
        "no dangling separator without a hint"
    );
}

#[test]
fn text_input_carries_value_and_name() {
    let f = form_of_all();
    let built = built_of(&f);
    let input = node(&built, field_id(4));
    assert_eq!(input.role(), A11yRole::TextInput);
    assert_eq!(input.label(), Some("名字"));
    assert_eq!(input.value(), Some("初始"));
    assert!(input.supports_action(A11yAction::Focus));
}

#[test]
fn buttons_are_individual_nodes_with_their_own_bounds() {
    let f = form_of_all();
    let built = built_of(&f);
    let ok = node(&built, sub_id(5, 0));
    let cancel = node(&built, sub_id(5, 1));
    assert_eq!(ok.role(), A11yRole::Button);
    assert_eq!(ok.label(), Some("好"));
    assert_eq!(cancel.label(), Some("取消"));
    // Buttons go right-to-left in the layout's construction but the rects are
    // distinct and side by side.
    let (bo, bc) = (ok.bounds().unwrap(), cancel.bounds().unwrap());
    assert!(
        bo.x0 != bc.x0 && bo.y0 == bc.y0,
        "side by side: {bo:?} {bc:?}"
    );
}

#[test]
fn disabled_button_is_marked_and_not_focusable() {
    let mut f = form_of_all();
    // Disable the whole buttons field: every button inert.
    f.set_field_enabled(5, false);
    let built = built_of(&f);
    let ok = node(&built, sub_id(5, 0));
    assert!(ok.is_disabled());
    assert!(!ok.supports_action(A11yAction::Focus));
}

#[test]
fn focus_mirrors_the_form_focus_exactly() {
    let mut f = form_of_all();
    // Focus the check (field 1): the tree focus is the check's node.
    f.focus_on(1);
    let built = built_of(&f);
    assert_eq!(built.update.focus, NodeId(field_id(1)));
    // Focus travels to the input: focus follows.
    f.focus_on(4);
    let built = built_of(&f);
    assert_eq!(built.update.focus, NodeId(field_id(4)));
    // No focus anywhere: the root carries it rather than a dangling id.
    let unfocused = Form::new("t", vec![Field::text("说明")]);
    let mut unfocused = unfocused;
    unfocused.layout(900, 700, 14);
    let built = build(&unfocused.a11y_snapshot("t"));
    assert_eq!(built.update.focus, NodeId(1));
}

#[test]
fn composite_focus_lands_on_the_selected_child() {
    let mut f = form_of_all();
    // The ARIA radio-group pattern: focus is the selected button, so arrowing
    // through the options is announced as focus movement.
    f.focus_on(2);
    let built = built_of(&f);
    assert_eq!(
        built.update.focus,
        NodeId(sub_id(2, 1)),
        "selected radio holds focus"
    );
    // Same for the list: selected option.
    f.focus_on(3);
    let built = built_of(&f);
    assert_eq!(
        built.update.focus,
        NodeId(sub_id(3, 1)),
        "selected option holds focus"
    );
}

#[test]
fn focus_reverse_mapping_covers_every_focusable_node() {
    let mut f = form_of_all();
    f.focus_on(1);
    let built = built_of(&f);
    // Every node with the Focus action has a reverse mapping to that field.
    for (id, node) in &built.update.nodes {
        if node.supports_action(A11yAction::Focus) {
            let act = built
                .actions
                .iter()
                .find(|(aid, _)| aid == id)
                .map(|(_, a)| *a);
            assert!(
                matches!(act, Some(FormAct::Focus { .. })),
                "node {id:?} reverse-mapped"
            );
        }
    }
    // Labels never reverse-map.
    assert!(built
        .actions
        .iter()
        .all(|(id, _)| *id != NodeId(field_id(0))));
}

#[test]
fn every_node_is_reachable_from_the_root() {
    let f = form_of_all();
    let built = built_of(&f);
    // Collect every child reference anywhere in the tree.
    let mut reachable: Vec<NodeId> = vec![NodeId(1)];
    for (_, n) in &built.update.nodes {
        reachable.extend(n.children().iter().copied());
    }
    for (id, _) in &built.update.nodes {
        assert!(reachable.contains(id), "node {id:?} reachable");
    }
    // And the tree focus points at a node that exists.
    let focus = built.update.focus;
    assert!(built.update.nodes.iter().any(|(id, _)| *id == focus));
}

// ───────────── focus action dispatch (the form half) ─────────────

#[test]
fn focus_stop_lands_exactly_and_commits() {
    let mut f = form_of_all();
    // A stop that exists: second button of the buttons row.
    let ev = f.focus_stop(5, 1);
    assert_eq!(ev, Event::None);
    assert_eq!(f.focused(), Some(5));
    // A stop that does not: text is not focusable, nothing moves.
    let ev = f.focus_stop(0, 0);
    assert_eq!(ev, Event::None);
    assert_eq!(f.focused(), Some(5), "invalid stops do not move focus");
    // Disabled fields are not stops either.
    f.set_field_enabled(1, false);
    f.focus_stop(1, 0);
    assert_eq!(f.focused(), Some(5));
}

#[test]
fn focus_stop_validates_button_subs() {
    let mut f = form_of_all();
    // Button sub 9 does not exist.
    f.focus_stop(5, 9);
    assert_ne!(f.focused(), Some(5));
    // Sub 0 does.
    f.focus_stop(5, 0);
    assert_eq!(f.focused(), Some(5));
}
