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
        KindSnap::List { items, body, .. } => {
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
        check.supports_action(A11yAction::Click),
        "clicking the check toggles it — implemented since step 2b, and advertised"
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
    // Radio state travels as Toggled — the platform mappings read the
    // aria-checked lineage for radios, and every cell carries it (an absent
    // property would be no SelectionItem pattern at all — the step-2b probe
    // found that hole).
    assert_eq!(second.toggled(), Some(Toggled::True));
    let first = node(&built, sub_id(2, 0));
    assert_eq!(first.toggled(), Some(Toggled::False));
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
    // Every row carries the selected property — an absent one is no
    // SelectionItem pattern, and the row becomes unselectable (probe-found).
    assert_eq!(plain.is_selected(), Some(false));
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
fn text_input_exposes_a_text_run_child() {
    let f = form_of_all();
    let built = built_of(&f);
    let input = node(&built, field_id(4));
    let kids = input.children();
    assert_eq!(kids.len(), 1, "exactly one run — the box is single-line");
    let run = node(&built, kids[0].0);
    assert_eq!(run.role(), A11yRole::TextRun);
    assert_eq!(run.value(), Some("初始"));
    // 初 and 始 are three UTF-8 bytes each, one entry per selectable character.
    assert_eq!(run.character_lengths(), &[3u8, 3u8][..]);
}

#[test]
fn caret_is_a_degenerate_selection_pointing_into_the_run() {
    let f = form_of_all();
    let built = built_of(&f);
    let input = node(&built, field_id(4));
    let run_id = input.children()[0];
    let sel = input
        .text_selection()
        .expect("the caret is always reported");
    // A fresh input's caret rests at the end — 初始 is two characters.
    assert_eq!(sel.focus.character_index, 2);
    assert_eq!(
        sel.anchor, sel.focus,
        "no selection is a degenerate one, not an absent one"
    );
    assert_eq!(sel.focus.node, run_id, "positions reference the run");
}

#[test]
fn selection_keeps_its_direction_in_the_tree() {
    let mut f = form_of_all();
    // Backwards selection: the fixed end at the end of the text, the moving
    // end at the start — exactly what shift+Home would shape.
    f.select_text(4, 2, 0);
    let built = built_of(&f);
    let input = node(&built, field_id(4));
    let sel = input.text_selection().unwrap();
    assert_eq!(sel.anchor.character_index, 2, "the fixed end stays put");
    assert_eq!(sel.focus.character_index, 0, "the caret moved to the start");
}

#[test]
fn word_starts_follow_the_editors_own_word_kinds() {
    let mut f = Form::new("词", vec![Field::input("名", "ab 甲cd", 40)]);
    f.layout(900, 700, 14);
    let built = built_of(&f);
    let input = node(&built, field_id(0));
    let run = node(&built, input.children()[0].0);
    // a,b one word; the space its own; 甲 its own kind; c,d one word —
    // boundaries at 2 (space), 3 (Han), 4 (word again), zero implicit.
    assert_eq!(run.word_starts(), &[2u8, 3u8, 4u8][..]);
}

#[test]
fn set_text_selection_action_follows_the_disabled_flag() {
    let f = form_of_all();
    let built = built_of(&f);
    assert!(
        acts_on(&built, field_id(4)).contains(&A11yAction::SetTextSelection),
        "an editable input answers SetTextSelection"
    );
    let mut f = form_of_all();
    f.set_field_enabled(4, false);
    let built = built_of(&f);
    assert!(
        !acts_on(&built, field_id(4)).contains(&A11yAction::SetTextSelection),
        "a disabled input cannot be re-shaped"
    );
}

#[test]
fn select_text_moves_the_caret_through_form_logic() {
    let mut f = form_of_all();
    f.select_text(4, 0, 1);
    let built = built_of(&f);
    let input = node(&built, field_id(4));
    let sel = input.text_selection().unwrap();
    assert_eq!(sel.focus.character_index, 1);
    // The focus lands on the input — same as clicking into it would.
    assert_eq!(f.focused(), Some(4));
    // A collapsed request (anchor == focus) is a bare caret, no selection.
    f.select_text(4, 2, 2);
    let built = built_of(&f);
    let sel = node(&built, field_id(4)).text_selection().unwrap();
    assert_eq!(sel.anchor, sel.focus);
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
                .find(|(aid, _, _)| aid == id)
                .map(|(_, _, a)| *a);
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
        .all(|(id, _, _)| *id != NodeId(field_id(0))));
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

// ───────────── value actions: the form half (step 2b) ─────────────
// Every assertion pins the same semantics the mouse and the keyboard have:
// snapping, clamping, commit composition, focus travel. The fixture layout is
// form_of_all: 0 text, 1 check, 2 choice, 3 list, 4 input, 5 buttons.

/// A numeric fixture: slider and number side by side.
fn numeric_form() -> Form {
    let mut f = Form::new(
        "调",
        vec![
            Field::slider("亮度", -100.0, 100.0, 1.0, 0.0, super::super::Fmt::Signed),
            Field::number("宽度", 1, 9999, 800, "px"),
        ],
    );
    f.layout(900, 700, 14);
    f
}

#[test]
fn activate_toggles_the_check_and_focuses_it() {
    let mut f = form_of_all();
    assert!(f.checked(1));
    let ev = f.activate(1, 0);
    assert_eq!(ev, Event::Changed(1));
    assert!(!f.checked(1), "the click-equivalent toggles");
    assert_eq!(
        f.focused(),
        Some(1),
        "focus follows, as a mouse click would"
    );
    // Toggling back reports again — every activation is a change here.
    assert_eq!(f.activate(1, 0), Event::Changed(1));
    assert!(f.checked(1));
}

#[test]
fn activate_selects_the_radio_cell() {
    let mut f = form_of_all();
    assert_eq!(f.selected(2), 1, "fixture starts on the middle cell");
    let ev = f.activate(2, 0);
    assert_eq!(ev, Event::Changed(2));
    assert_eq!(f.selected(2), 0);
    // Clicking the already-selected cell changes nothing — same as the mouse.
    assert_eq!(f.activate(2, 0), Event::None);
}

#[test]
fn activate_picks_list_rows_by_their_absolute_index() {
    // Six rows in a three-row viewport: scrolling first must not shift the
    // meaning of the row the client points at — the tree numbers rows by their
    // place in the item sequence, and the action carries that number back.
    let mut f = Form::new(
        "挑",
        vec![Field::list_of(
            vec![
                Item::new("一", ""),
                Item::new("二", ""),
                Item::new("三", ""),
                Item::new("四", ""),
                Item::new("五", ""),
                Item::new("六", ""),
            ],
            0,
            3,
        )],
    );
    f.layout(900, 700, 14);
    f.scroll_rows(0, true);
    let ev = f.activate(0, 4);
    assert_eq!(ev, Event::Changed(0));
    assert_eq!(
        f.selected(0),
        4,
        "absolute index 4, wherever the viewport is"
    );
}

#[test]
fn activate_on_the_selected_row_of_a_repeat_list_reports_again() {
    let mut f = Form::new(
        "连",
        vec![Field::list(&["甲", "乙"], 0).with_repeat_clicks()],
    );
    f.layout(900, 700, 14);
    assert_eq!(
        f.activate(0, 0),
        Event::Changed(0),
        "repeat-click reports once more"
    );
    // Without the repeat flag the same click is a no-op.
    let mut g = Form::new("连", vec![Field::list(&["甲", "乙"], 0)]);
    g.layout(900, 700, 14);
    assert_eq!(g.activate(0, 0), Event::None);
}

#[test]
fn activate_fires_enabled_buttons_only() {
    let mut f = form_of_all();
    assert_eq!(f.activate(5, 0), Event::Button("ok"));
    assert_eq!(f.focused(), Some(5));
    // Out-of-range sub: nothing fires, nothing breaks.
    assert_eq!(f.activate(5, 9), Event::None);
}

#[test]
fn activate_on_a_disabled_field_is_a_no_op() {
    let mut f = form_of_all();
    f.set_field_enabled(1, false);
    assert_eq!(f.activate(1, 0), Event::None);
    assert!(f.checked(1), "untouched");
    // And focus did not travel into a disabled field.
    assert_ne!(f.focused(), Some(1));
}

#[test]
fn activate_commits_a_half_typed_number_first() {
    let mut f = numeric_form();
    // Type half a number into the box, then click the slider: the edit commits
    // first, exactly the mouse's discipline, and the commit's event does not
    // swallow the click's own.
    f.focus_on(1);
    for c in "12".chars() {
        f.key(super::super::Key::Char(c), super::super::Mods::default());
    }
    let ev = f.activate(0, 0);
    assert_eq!(ev, Event::None, "the slider click itself changed nothing");
    assert_eq!(
        f.number(1),
        12,
        "but the half-typed edit committed on the way"
    );
}

#[test]
fn step_value_steps_the_number_within_its_bounds() {
    let mut f = numeric_form();
    assert_eq!(f.step_value(1, true), Event::Changed(1));
    assert_eq!(f.number(1), 801);
    assert_eq!(f.step_value(1, false), Event::Changed(1));
    assert_eq!(f.number(1), 800);
    // Stepping down past the minimum clamps into silence: 1 is the floor.
    for _ in 0..799 {
        f.step_value(1, false);
    }
    assert_eq!(f.number(1), 1);
    assert_eq!(
        f.step_value(1, false),
        Event::None,
        "at the floor there is nothing to report"
    );
}

#[test]
fn step_value_steps_the_slider_with_its_own_step() {
    let mut f = numeric_form();
    assert_eq!(f.step_value(0, true), Event::Changed(0));
    let Some(Field::Slider(s)) = f.field(0) else {
        panic!("slider");
    };
    assert_eq!(s.value, 1.0, "one plain step — not the shifted big step");
}

#[test]
fn set_numeric_snaps_the_slider_like_a_landing_drag() {
    let mut f = numeric_form();
    // 3.4 with step 1.0 snaps to 3.0 — the drag's landing discipline, not a raw write.
    assert_eq!(f.set_numeric(0, 3.4), Event::Changed(0));
    let Some(Field::Slider(s)) = f.field(0) else {
        panic!("slider");
    };
    assert_eq!(s.value, 3.0);
    // Setting the value it already has is silence.
    assert_eq!(f.set_numeric(0, 3.0), Event::None);
}

#[test]
fn set_numeric_clamps_and_rounds_the_number() {
    let mut f = numeric_form();
    assert_eq!(f.set_numeric(1, 20000.0), Event::Changed(1));
    assert_eq!(f.number(1), 9999, "clamped to the box's max");
    assert_eq!(f.set_numeric(1, 42.6), Event::Changed(1));
    assert_eq!(f.number(1), 43, "the box holds integers");
}

#[test]
fn replace_text_replaces_like_typing_would() {
    let mut f = form_of_all();
    assert_eq!(f.input(4), "初始");
    let ev = f.replace_text(4, "写进来的");
    assert_eq!(ev, Event::Changed(4));
    assert_eq!(f.input(4), "写进来的");
    assert_eq!(f.focused(), Some(4), "focus follows the SetValue");
    // Replacing with what is already there: the box ends unchanged, so silence.
    assert_eq!(f.replace_text(4, "写进来的"), Event::None);
    // Newlines count as spaces — the box is one line, same as typed input.
    f.replace_text(4, "两\n行");
    assert_eq!(f.input(4), "两 行");
}

#[test]
fn replace_text_truncates_at_max_chars() {
    let mut f = Form::new("截", vec![Field::input("名", "", 4)]);
    f.layout(900, 700, 14);
    f.replace_text(0, "六个字进去了吗");
    assert_eq!(
        f.input(0).chars().count(),
        4,
        "the tail is dropped at max_chars"
    );
}

#[test]
fn scroll_rows_moves_the_viewport_not_the_focus() {
    let mut f = Form::new(
        "滚",
        vec![Field::list_of(
            (0..8).map(|_i| Item::new("行", "")).collect::<Vec<_>>(),
            0,
            3,
        )],
    );
    f.layout(900, 700, 14);
    f.focus_on(0);
    f.scroll_rows(0, true);
    let top = match f.field(0) {
        Some(Field::List(l)) => l.top(),
        _ => panic!("list"),
    };
    assert_eq!(top, 3, "one step is the wheel's notch — three rows");
    assert_eq!(f.focused(), Some(0), "scrolling never moves the focus");
    // Scrolling back up returns the viewport.
    f.scroll_rows(0, false);
    let top = match f.field(0) {
        Some(Field::List(l)) => l.top(),
        _ => panic!("list"),
    };
    assert_eq!(top, 0);
}

#[test]
fn scroll_rows_does_not_choke_on_unscrollable_lists() {
    let mut f = form_of_all();
    // form_of_all's list fits its viewport — scrolling it is a no-op, not a panic.
    f.scroll_rows(3, true);
    f.scroll_rows(3, false);
    // And scrolling a non-list is nothing at all.
    f.scroll_rows(1, true);
}

// ───────────── value actions: what the tree advertises (step 2b) ─────────────

fn acts_on(built: &crate::a11y::BuiltTree<FormAct>, id: u64) -> Vec<A11yAction> {
    let mut v: Vec<A11yAction> = built
        .actions
        .iter()
        .filter(|(aid, _, _)| *aid == NodeId(id))
        .map(|(_, a, _)| *a)
        .collect();
    v.sort();
    v
}

#[test]
fn widgets_advertise_exactly_the_actions_they_implement() {
    let f = form_of_all();
    let built = built_of(&f);
    // Check: focus + click. Indices per the fixture: 1 check, 4 input, 5 buttons.
    assert_eq!(
        acts_on(&built, field_id(1)),
        vec![A11yAction::Click, A11yAction::Focus],
        "check box"
    );
    // Text input: focus + value setting + selection shaping, no click
    // (clicking text is just focus).
    assert_eq!(
        acts_on(&built, field_id(4)),
        vec![
            A11yAction::Focus,
            A11yAction::SetTextSelection,
            A11yAction::SetValue
        ],
        "text input"
    );
    // Buttons: focus + click each.
    assert_eq!(
        acts_on(&built, sub_id(5, 0)),
        vec![A11yAction::Click, A11yAction::Focus],
        "button"
    );
    // Radio cells: focus + click.
    assert_eq!(
        acts_on(&built, sub_id(2, 0)),
        vec![A11yAction::Click, A11yAction::Focus],
        "radio cell"
    );
    // The listbox itself: no scroll here — the fixture's rows all fit.
    assert!(
        acts_on(&built, field_id(3)).is_empty(),
        "unscrollable listbox"
    );
}

#[test]
fn numeric_widgets_advertise_step_and_set() {
    let f = numeric_form();
    let built = built_of(&f);
    for i in 0..2 {
        assert_eq!(
            acts_on(&built, field_id(i)),
            vec![
                A11yAction::Focus,
                A11yAction::Decrement,
                A11yAction::Increment,
                A11yAction::SetValue
            ],
            "field {i} steps and sets"
        );
    }
}

#[test]
fn scrollable_listboxes_advertise_scroll() {
    let f = Form::new(
        "滚",
        vec![Field::list_of(
            (0..8).map(|_i| Item::new("行", "")).collect::<Vec<_>>(),
            0,
            3,
        )],
    );
    let mut f = f;
    f.layout(900, 700, 14);
    let built = built_of(&f);
    assert_eq!(
        acts_on(&built, field_id(0)),
        vec![A11yAction::ScrollDown, A11yAction::ScrollUp],
        "a list that outgrows its viewport scrolls"
    );
}

#[test]
fn reverse_mapping_distinguishes_actions_on_one_node() {
    // The regression guard for two-key lookup: one node offers Focus and Click,
    // and each request type must map to its own form action — the first-match
    // lookup step 2a had would conflate them.
    let f = form_of_all();
    let built = built_of(&f);
    let id = NodeId(field_id(1));
    let by_click = built
        .actions
        .iter()
        .find(|(aid, a, _)| *aid == id && *a == A11yAction::Click)
        .map(|(_, _, act)| *act);
    let by_focus = built
        .actions
        .iter()
        .find(|(aid, a, _)| *aid == id && *a == A11yAction::Focus)
        .map(|(_, _, act)| *act);
    assert_eq!(by_click, Some(FormAct::Activate { field: 1, sub: 0 }));
    assert_eq!(by_focus, Some(FormAct::Focus { field: 1, sub: 0 }));
}

#[test]
fn list_rows_reverse_map_their_absolute_index() {
    // Scrolled viewport: the first visible row is item 3, and its Click must
    // carry 3 — not the visible position 0.
    let mut f = Form::new(
        "滚",
        vec![Field::list_of(
            (0..8).map(|_i| Item::new("行", "")).collect::<Vec<_>>(),
            0,
            3,
        )],
    );
    f.layout(900, 700, 14);
    f.scroll_rows(0, true);
    let built = built_of(&f);
    let indexed = built
        .actions
        .iter()
        .filter_map(|(aid, a, act)| {
            if *a == A11yAction::Click {
                if let FormAct::Activate { field: 0, sub } = act {
                    return Some((*aid, *sub));
                }
            }
            None
        })
        .collect::<Vec<_>>();
    assert!(
        indexed.iter().all(|(_, sub)| *sub >= 3),
        "visible rows carry absolute indices: {indexed:?}"
    );
}

#[test]
fn disabled_fields_advertise_no_value_actions() {
    let mut f = numeric_form();
    f.set_field_enabled(0, false);
    let built = built_of(&f);
    assert!(
        acts_on(&built, field_id(0)).is_empty(),
        "a disabled slider offers nothing — honesty one level up from the form logic"
    );
}

#[test]
fn actions_on_a_field_that_is_not_there_are_no_ops_not_panics() {
    // A stale tree can name a field the form no longer has (the settings detail
    // swaps field types in place). Every action must quietly do nothing.
    let mut f = form_of_all();
    // form_of_all has six fields; 99 is nowhere.
    let far = 99;
    assert_eq!(f.activate(far, 0), Event::None);
    assert_eq!(f.step_value(far, true), Event::None);
    assert_eq!(f.set_numeric(far, 1.0), Event::None);
    assert_eq!(f.replace_text(far, "x"), Event::None);
    f.scroll_rows(far, true);
    assert_ne!(
        f.focused(),
        Some(far),
        "focus never moved onto the nonexistent field"
    );
}

/// A static text's accessible name rides its VALUE — accesskit's
/// `label_comes_from_value` rule for the Label role. The step-2 probes never
/// asserted on this and the welcome probe caught the empty names.
#[test]
fn a_text_fields_name_is_its_value() {
    let built = built_of(&form_of_all());
    // field 0 is the note text in the all-of fixture
    let n = node(&built, 1000);
    assert_eq!(n.role(), A11yRole::Label);
    assert_eq!(
        n.value(),
        Some("说明"),
        "the name-carrying property is the value"
    );
}

#[test]
fn segments_strip_a11y_focus_and_activation() {
    use super::super::{Key, Mods, Seg};
    use super::act;
    use crate::ui::icons::Icon;

    let mut f = Form::new(
        "标注",
        vec![Field::segments(
            "",
            vec![
                Seg::Icons {
                    icons: vec![Icon::Pen, Icon::Marker],
                    names: vec!["画笔".into(), "记号笔".into()],
                    selected: Some(0),
                },
                Seg::Sep,
                Seg::Actions {
                    icons: vec![Icon::Undo, Icon::Redo],
                    ids: vec!["undo", "redo"],
                    names: vec!["撤销".into(), "重做".into()],
                    enabled: vec![true, false],
                },
            ],
        )],
    );
    f.layout(600, 200, 14);

    let built = built_of(&f);
    // Separator is omitted; four interactive cells are exposed.
    assert_eq!(node(&built, field_id(0)).children().len(), 4);
    assert_eq!(node(&built, sub_id(0, 0)).role(), A11yRole::RadioButton);
    assert_eq!(node(&built, sub_id(0, 0)).toggled(), Some(Toggled::True));
    assert_eq!(node(&built, sub_id(0, 2)).role(), A11yRole::Button);
    assert!(node(&built, sub_id(0, 3)).is_disabled());
    assert!(acts_on(&built, sub_id(0, 3)).is_empty());
    assert_eq!(built.update.focus, NodeId(sub_id(0, 0)));

    // Moving the keyboard cursor updates the reported tree focus.
    f.key(Key::Right, Mods::default());
    let built = built_of(&f);
    assert_eq!(built.update.focus, NodeId(sub_id(0, 1)));

    // Screen-reader Click activates both exclusive cells and enabled action cells.
    assert_eq!(
        act(&mut f, FormAct::Activate { field: 0, sub: 1 }, None),
        Event::Changed(0)
    );
    assert_eq!(
        act(&mut f, FormAct::Activate { field: 0, sub: 2 }, None),
        Event::Button("undo")
    );
    assert_eq!(
        act(&mut f, FormAct::Activate { field: 0, sub: 3 }, None),
        Event::None
    );
}
