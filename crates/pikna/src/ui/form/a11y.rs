//! Accessibility tree extraction and construction for forms (Issue #35, step 2):
//! what a screen reader is told about a form — the settings window being the
//! first consumer.
//!
//! Unlike the main window (step 1), a form has real keyboard focus travel, so
//! the tree focus is meaningful here: it mirrors the form's own focus, and a
//! client asking to focus a node moves the form focus to match. Step 2b adds
//! the value-changing actions (Click, stepping, value setting, scrolling) —
//! every one of them lands on the same form logic the mouse and the keyboard
//! use (`Form::activate` and siblings in `access.rs`), so there is no parallel
//! logic path to drift out of sync; nodes advertise only what genuinely works.
//!
//! Layout of the module: ungated pure-data extraction ([`Form::a11y_snapshot`] —
//! same discipline as the main window's `Snapshot`), and the construction half
//! (`build`) gated with the platform adapters, tested where it compiles.

use super::layout::{
    button_rects, choice_cells, input_box, list_body, list_item, number_box, segments_cells,
    slider_parts, Rect,
};
use super::{Field, Form};

/// What a node does when a client targets it. The variants mirror the accesskit
/// action types one to one — the dispatch picks by the request's action type.
/// The type itself is ungated (it is a type parameter of the settings window's
/// host field); its variants are constructed only where the construction half
/// compiles.
#[cfg_attr(
    not(all(feature = "a11y", any(windows, target_os = "macos"))),
    allow(dead_code)
)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FormAct {
    /// Move the form's keyboard focus to this field (and this button, for a
    /// buttons row — `sub` is 0 everywhere else). Answers `Action::Focus`.
    Focus { field: usize, sub: usize },
    /// The click-equivalent: fire the button, toggle the check box, select the
    /// radio cell or the list row. `sub` is the button index, the cell index,
    /// or the **absolute** item index in the list. Answers `Action::Click`.
    Activate { field: usize, sub: usize },
    /// Step a slider or a number box. Answers `Action::Increment`/`Decrement`.
    Step { field: usize, up: bool },
    /// Set an absolute numeric value. Answers `Action::SetValue` with numeric
    /// data (the value itself travels in the request's data).
    SetNumeric { field: usize },
    /// Replace a text input's content. Answers `Action::SetValue` with string
    /// data.
    SetText { field: usize },
    /// Move the caret or reshape the selection in a text input. Answers
    /// `Action::SetTextSelection`; the anchor and focus character indices
    /// travel in the request's data.
    SetTextSelection { field: usize },
    /// Scroll a list's viewport. Answers `Action::ScrollUp`/`ScrollDown` on the
    /// listbox node itself.
    ScrollList { field: usize, down: bool },
}

/// Translate a tree action into the form event it commits to. Both form-hosting
/// surfaces — the settings window and the main window's tool panels — dispatch
/// through this one translation, so the two can never drift apart: every action
/// lands on the same form logic the mouse and the keyboard use (`access.rs`).
/// `data` is the request's payload: `SetValue` carries the value to set.
///
/// Gated exactly like the form logic it calls (`access.rs` — the methods exist
/// only where an adapter does); both dispatching surfaces are gated the same
/// way, so nothing ungated ever reaches for it.
#[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
pub fn act(form: &mut Form, act: FormAct, data: Option<&accesskit::ActionData>) -> super::Event {
    use accesskit::ActionData;
    match act {
        FormAct::Focus { field, sub } => form.focus_stop(field, sub),
        FormAct::Activate { field, sub } => form.activate(field, sub),
        FormAct::Step { field, up } => form.step_value(field, up),
        FormAct::ScrollList { field, down } => {
            form.scroll_rows(field, down);
            // Scrolling never reports an event but always repaints.
            super::Event::None
        }
        FormAct::SetNumeric { field } => match data {
            // A string-valued SetValue on a numeric control parses like typed
            // input would; anything else is not a value the control can hold,
            // and the request is dropped.
            Some(ActionData::NumericValue(v)) => form.set_numeric(field, *v),
            Some(ActionData::Value(v)) => v
                .parse::<f64>()
                .map_or(super::Event::None, |v| form.set_numeric(field, v)),
            _ => super::Event::None,
        },
        FormAct::SetText { field } => match data {
            Some(ActionData::Value(v)) => form.replace_text(field, v),
            _ => super::Event::None,
        },
        FormAct::SetTextSelection { field } => match data {
            // The positions reference this input's own text run; the character
            // index is what carries the meaning here. Anything malformed is a
            // dropped request, same discipline as the other payloads.
            Some(ActionData::SetTextSelection(sel)) => {
                form.select_text(field, sel.anchor.character_index, sel.focus.character_index)
            }
            _ => super::Event::None,
        },
    }
}

/// One visible list item as the tree needs it.
#[derive(Clone, Debug, PartialEq)]
pub struct ItemSnap {
    pub name: String,
    /// Right-side dim supplement; empty when there is none.
    pub hint: String,
    pub rect: Rect,
    /// The item's absolute index in the list's item sequence — actions carry
    /// it back so clicking a visible row selects the right item no matter how
    /// far the viewport is scrolled.
    pub index: usize,
    pub selected: bool,
    /// Group heading rows are exposed but not selectable (they are not options
    /// in the listbox sense — a disabled option is the honest mapping).
    pub heading: bool,
}

/// One interactive cell of a strip (see `KindSnap::Segments`).
#[derive(Clone, Debug, PartialEq)]
pub struct SegCellSnap {
    pub name: String,
    pub rect: Rect,
    /// Radio-like cells carry their toggle state; action cells carry enabled.
    pub toggled: Option<bool>,
    pub enabled: bool,
    /// Flat index across the strip's interactive cells — the activation `sub`.
    pub flat: usize,
}

/// One field of the form, as the tree needs it. Hidden fields are dropped at
/// extraction; disabled ones are carried with the flag (they are visible, just
/// not operable — same honesty as the toolbar's disabled buttons).
#[derive(Clone, Debug, PartialEq)]
pub struct FieldSnap {
    /// The field's index in the form — node identity across rebuilds.
    pub index: usize,
    /// The row the field occupies, in window coordinates.
    pub rect: Rect,
    pub disabled: bool,
    pub kind: KindSnap,
}

#[derive(Clone, Debug, PartialEq)]
pub enum KindSnap {
    /// Static text (`Text`/`Lead` — no interaction).
    Label(String),
    Slider {
        label: String,
        value: f64,
        min: f64,
        max: f64,
        step: f64,
        /// The track part of the row.
        control: Rect,
    },
    Number {
        label: String,
        value: i64,
        min: i64,
        max: i64,
        control: Rect,
    },
    /// Horizontal segmented radio: the group is the field, the cells the options.
    Choice {
        label: String,
        options: Vec<(String, Rect)>,
        selected: usize,
    },
    /// Compact strip of heterogeneous cells: every interactive cell becomes a
    /// child — radio-like for the exclusive groups (tools, dots, chips), plain
    /// buttons for the momentary actions. Separators are not exposed.
    Segments {
        label: String,
        cells: Vec<SegCellSnap>,
        cursor: usize,
    },
    List {
        /// Currently visible items only — they are the only ones with real bounds
        /// (the list is a windowed viewport; scrolling is keyboard-operable and
        /// the tree updates as it scrolls).
        items: Vec<ItemSnap>,
        body: Rect,
        /// Whether the viewport can scroll at all — scroll actions are
        /// advertised only then.
        scrollable: bool,
    },
    Check {
        label: String,
        on: bool,
        control: Rect,
    },
    Input {
        label: String,
        /// Placeholder written dimly inside an empty box; the fallback name when
        /// the label is empty (a nameless text input is worse than a missing one).
        hint: String,
        text: String,
        /// The caret's character index (the position it sits before) — the
        /// selection's focus end. Reading the caret is what makes a screen
        /// reader able to track editing at all.
        caret: usize,
        /// The selection's fixed end when there is one, direction kept
        /// (`anchor` past `caret` is a backwards selection). `None` — or equal
        /// to the caret — is a bare caret, reported as a degenerate selection.
        anchor: Option<usize>,
        control: Rect,
    },
    /// Right-aligned push buttons: label, rect, enabled. The row itself is not
    /// a node — the buttons are direct children of the window.
    Buttons(Vec<(String, Rect, bool)>),
    Progress {
        label: String,
        /// 0.0..=1.0.
        frac: f32,
        control: Rect,
    },
}

/// Everything the tree is built from, compared as a whole for change detection
/// (same discipline as the main window's `Snapshot`).
#[derive(Clone, Debug, PartialEq)]
pub struct FormSnapshot {
    /// Window title; doubles as the root node's name.
    pub title: String,
    pub fields: Vec<FieldSnap>,
    /// The form's keyboard focus: (field index, sub) — mapped to a node in `build`.
    pub focus: Option<(usize, usize)>,
    /// The whole panel's rectangle in window coordinates — the container node's
    /// bounds when the form is embedded (a tool panel in the main window) rather
    /// than a window of its own (the settings window).
    pub panel: Rect,
}

impl Form {
    /// Extract whatever the tree says about the form right now. Pure reading —
    /// cheap: field values cloned, geometry recomputed with the same functions
    /// the hit-testing and painting use, so the tree agrees with the screen
    /// pixel for pixel.
    pub fn a11y_snapshot(&self, title: &str) -> FormSnapshot {
        let m = &self.m;
        let mut fields = Vec::new();
        for (i, field) in self.fields.iter().enumerate() {
            if self.hidden.contains(&i) {
                continue;
            }
            let row = self.rows.get(i).copied().unwrap_or_default();
            let disabled = self.off.contains(&i);
            let kind = match field {
                // Empty static text is noise in the tree — it fills in lazily
                // (the description rows), and appears then.
                Field::Text(t) | Field::Lead(t) if t.is_empty() => continue,
                Field::Text(t) | Field::Lead(t) => KindSnap::Label(t.clone()),
                Field::Gap | Field::Rule => continue,
                Field::Slider(s) => {
                    let (_, track, _) = slider_parts(row, m);
                    KindSnap::Slider {
                        label: s.label.to_string(),
                        value: s.value,
                        min: s.min,
                        max: s.max,
                        step: s.step,
                        control: track,
                    }
                }
                Field::Number(n) => KindSnap::Number {
                    label: n.label.to_string(),
                    value: n.value,
                    min: n.min,
                    max: n.max,
                    control: number_box(row, m),
                },
                Field::Choice(c) => {
                    let cells = choice_cells(row, !c.label.is_empty(), &c.options, m);
                    KindSnap::Choice {
                        label: c.label.to_string(),
                        options: c
                            .options
                            .iter()
                            .cloned()
                            .zip(cells.iter().copied())
                            .collect(),
                        selected: c.selected,
                    }
                }
                Field::Segments(s) => {
                    let cells = segments_cells(row, &s.segs, m);
                    let mut snaps = Vec::new();
                    for cell in &cells {
                        let Some(ci) = cell.cell else { continue };
                        let seg = &s.segs[cell.seg];
                        let toggled = match seg {
                            crate::ui::form::Seg::Icons { selected, .. } => {
                                Some(*selected == Some(ci))
                            }
                            crate::ui::form::Seg::SizeDots { selected, .. } => {
                                Some(*selected == Some(ci))
                            }
                            crate::ui::form::Seg::Toggles { active, .. }
                            | crate::ui::form::Seg::Pills { active, .. } => active.get(ci).copied(),
                            crate::ui::form::Seg::Dropdown { open, .. } => Some(*open),
                            crate::ui::form::Seg::Palette {
                                picker_open,
                                selected,
                                ..
                            } => {
                                if ci == 0 {
                                    Some(*picker_open)
                                } else {
                                    Some(*selected == Some(ci - 1))
                                }
                            }
                            _ => None,
                        };
                        snaps.push(SegCellSnap {
                            name: s.cell_name(cell.flat),
                            rect: cell.rect,
                            toggled,
                            enabled: s.cell_enabled(cell.flat),
                            flat: cell.flat,
                        });
                    }
                    KindSnap::Segments {
                        label: s.label.to_string(),
                        cells: snaps,
                        cursor: s.cursor,
                    }
                }
                Field::List(l) => {
                    let body = list_body(row, l.scrollable(), m);
                    let top = l.top();
                    let shown = l.shown();
                    let mut items = Vec::new();
                    for (vi, k) in (top..(top + shown).min(l.items.len())).enumerate() {
                        let item = &l.items[k];
                        items.push(ItemSnap {
                            name: item.name.clone(),
                            hint: item.hint.clone(),
                            rect: list_item(body, vi, m),
                            index: k,
                            selected: k == l.selected,
                            heading: item.heading,
                        });
                    }
                    KindSnap::List {
                        items,
                        body,
                        scrollable: l.scrollable(),
                    }
                }
                Field::Check(c) => KindSnap::Check {
                    label: c.label.clone(),
                    on: c.on,
                    control: row,
                },
                Field::Input(t) => KindSnap::Input {
                    label: t.label.to_string(),
                    hint: t.hint.to_string(),
                    text: t.text().to_string(),
                    caret: t.caret(),
                    anchor: t.anchor(),
                    control: input_box(row, m),
                },
                Field::Buttons(bs) => {
                    let labels: Vec<&str> = bs.iter().map(|b| b.label.as_str()).collect();
                    let rects = button_rects(row, &labels, m);
                    KindSnap::Buttons(
                        bs.iter()
                            .zip(rects.iter())
                            .map(|(b, r)| (b.label.clone(), *r, b.enabled))
                            .collect(),
                    )
                }
                Field::Progress(p) => KindSnap::Progress {
                    label: p.label.clone(),
                    frac: p.frac,
                    control: row,
                },
            };
            fields.push(FieldSnap {
                index: i,
                rect: row,
                disabled,
                kind,
            });
        }
        FormSnapshot {
            title: title.to_string(),
            fields,
            focus: self.focus.map(|f| (f.field, f.sub)),
            panel: self.panel,
        }
    }
}

/// The construction half: accesskit nodes out of the extraction. Gated with the
/// platform adapters (same discipline as the main window's `tree` module).
#[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
pub mod tree {
    use accesskit::{
        Action as A11yAction, Node, NodeId, Orientation, Role, Toggled, TreeId, TreeInfo,
        TreeUpdate,
    };

    use super::super::layout::Rect;
    use super::{FieldSnap, FormAct, FormSnapshot, KindSnap};
    use crate::a11y::{a11y_rect as rect, BuiltTree};

    /// The settings tree's root — same id as the main window's, which is fine:
    /// each window's adapter is a tree of its own.
    pub const ROOT: NodeId = NodeId(1);

    /// Node id of the field itself (or its container, for choice/list).
    /// Stride leaves room for 999 sub-parts per field; `base` shifts the whole
    /// form out of the way of whatever tree embeds it (zero for a window of its
    /// own — the settings window).
    fn field_id(base: u64, index: usize) -> NodeId {
        NodeId(base + 1000 * (index as u64 + 1))
    }

    /// Node id of sub-part `sub` (button, radio cell, list item) of a field.
    fn sub_id(base: u64, index: usize, sub: usize) -> NodeId {
        NodeId(base + 1000 * (index as u64 + 1) + 1 + sub as u64)
    }

    /// The nodes a form produces, without a root of its own: what an embedding
    /// tree needs to splice a form in — the settings window wraps them in a
    /// Window root instead (see [`build`]).
    pub struct FormNodes {
        pub nodes: Vec<(NodeId, Node)>,
        pub actions: Vec<(NodeId, A11yAction, FormAct)>,
        /// Field-level node ids in field order — the children of whichever
        /// container the form hangs under.
        pub top: Vec<NodeId>,
        /// The node the form's keyboard focus maps to, if it maps anywhere.
        pub focus: Option<NodeId>,
    }

    fn bounds(r: Rect) -> accesskit::Rect {
        rect(r.x, r.y, r.w, r.h)
    }

    /// Shared tail of a focusable control node: the Focus action (the one thing
    /// step 2a genuinely supports) and its reverse mapping.
    fn focusable(
        node: &mut Node,
        actions: &mut Vec<(NodeId, A11yAction, FormAct)>,
        id: NodeId,
        field: usize,
        sub: usize,
    ) {
        node.add_action(A11yAction::Focus);
        actions.push((id, A11yAction::Focus, FormAct::Focus { field, sub }));
    }

    /// Advertise one action on a node and record its reverse mapping. A node
    /// offers exactly what the form logic underneath genuinely implements —
    /// the client reads the action set to learn what it may ask for.
    fn act(
        node: &mut Node,
        actions: &mut Vec<(NodeId, A11yAction, FormAct)>,
        id: NodeId,
        action: A11yAction,
        form_act: FormAct,
    ) {
        node.add_action(action);
        actions.push((id, action, form_act));
    }

    /// Build the form's nodes without a root of their own. `base` shifts every
    /// id — an embedding tree picks a base that does not collide with its own
    /// numbering; the settings window passes zero. Focus mirrors the form's
    /// own: composite widgets (radio group, listbox) put it on the selected
    /// child — the ARIA pattern — so arrow-key selection changes are announced
    /// as focus moves; everything else carries it on the field's own node.
    pub fn nodes_for(snap: &FormSnapshot, base: u64) -> FormNodes {
        let mut nodes = Vec::new();
        let mut actions = Vec::new();
        let mut root_children = Vec::new();

        for f in &snap.fields {
            let fid = field_id(base, f.index);
            match &f.kind {
                KindSnap::Label(text) => {
                    let mut node = Node::new(Role::Label);
                    // A Label's accessible name comes from its VALUE, not its
                    // label (accesskit's `label_comes_from_value` — the role is
                    // the aria-label-of-itself kind). Setting the label instead
                    // leaves the node nameless in UIA, which the step-2 probes
                    // never asserted on — the welcome probe caught it.
                    node.set_value(text.clone());
                    node.set_bounds(bounds(f.rect));
                    nodes.push((fid, node));
                    root_children.push(fid);
                }
                KindSnap::Slider {
                    label,
                    value,
                    min,
                    max,
                    step,
                    control,
                } => {
                    let mut node = Node::new(Role::Slider);
                    node.set_label(label.clone());
                    node.set_bounds(bounds(*control));
                    node.set_numeric_value(*value);
                    node.set_min_numeric_value(*min);
                    node.set_max_numeric_value(*max);
                    node.set_numeric_value_step(*step);
                    node.set_orientation(Orientation::Horizontal);
                    operable(&mut node, &mut actions, fid, f);
                    if !f.disabled {
                        act(
                            &mut node,
                            &mut actions,
                            fid,
                            A11yAction::Increment,
                            FormAct::Step {
                                field: f.index,
                                up: true,
                            },
                        );
                        act(
                            &mut node,
                            &mut actions,
                            fid,
                            A11yAction::Decrement,
                            FormAct::Step {
                                field: f.index,
                                up: false,
                            },
                        );
                        act(
                            &mut node,
                            &mut actions,
                            fid,
                            A11yAction::SetValue,
                            FormAct::SetNumeric { field: f.index },
                        );
                    }
                    nodes.push((fid, node));
                    root_children.push(fid);
                }
                KindSnap::Number {
                    label,
                    value,
                    min,
                    max,
                    control,
                } => {
                    let mut node = Node::new(Role::SpinButton);
                    node.set_label(label.clone());
                    node.set_bounds(bounds(*control));
                    node.set_numeric_value(*value as f64);
                    node.set_min_numeric_value(*min as f64);
                    node.set_max_numeric_value(*max as f64);
                    operable(&mut node, &mut actions, fid, f);
                    if !f.disabled {
                        act(
                            &mut node,
                            &mut actions,
                            fid,
                            A11yAction::Increment,
                            FormAct::Step {
                                field: f.index,
                                up: true,
                            },
                        );
                        act(
                            &mut node,
                            &mut actions,
                            fid,
                            A11yAction::Decrement,
                            FormAct::Step {
                                field: f.index,
                                up: false,
                            },
                        );
                        act(
                            &mut node,
                            &mut actions,
                            fid,
                            A11yAction::SetValue,
                            FormAct::SetNumeric { field: f.index },
                        );
                    }
                    nodes.push((fid, node));
                    root_children.push(fid);
                }
                KindSnap::Choice {
                    label,
                    options,
                    selected,
                } => {
                    let mut group = Node::new(Role::RadioGroup);
                    if !label.is_empty() {
                        group.set_label(label.clone());
                    }
                    group.set_bounds(bounds(f.rect));
                    let mut kids = Vec::new();
                    for (k, (name, cell)) in options.iter().enumerate() {
                        let id = sub_id(base, f.index, k);
                        let mut radio = Node::new(Role::RadioButton);
                        radio.set_label(name.clone());
                        radio.set_bounds(bounds(*cell));
                        // Radio state is Toggled in the platform mappings (the
                        // aria-checked lineage), and it must be set on every cell —
                        // an absent property is no SelectionItem pattern at all.
                        radio.set_toggled(if k == *selected {
                            Toggled::True
                        } else {
                            Toggled::False
                        });
                        if f.disabled {
                            radio.set_disabled();
                        } else {
                            focusable(&mut radio, &mut actions, id, f.index, 0);
                            act(
                                &mut radio,
                                &mut actions,
                                id,
                                A11yAction::Click,
                                FormAct::Activate {
                                    field: f.index,
                                    sub: k,
                                },
                            );
                        }
                        kids.push(id);
                        nodes.push((id, radio));
                    }
                    group.set_children(kids);
                    nodes.push((fid, group));
                    root_children.push(fid);
                }
                KindSnap::Segments { label, cells, .. } => {
                    let mut group = Node::new(Role::Group);
                    if !label.is_empty() {
                        group.set_label(label.clone());
                    }
                    group.set_bounds(bounds(f.rect));
                    let mut kids = Vec::new();
                    for cell in cells {
                        let id = sub_id(base, f.index, cell.flat);
                        let radio_like = cell.toggled.is_some();
                        let mut node = Node::new(if radio_like {
                            Role::RadioButton
                        } else {
                            Role::Button
                        });
                        node.set_label(cell.name.clone());
                        node.set_bounds(bounds(cell.rect));
                        if let Some(on) = cell.toggled {
                            node.set_toggled(if on { Toggled::True } else { Toggled::False });
                        }
                        if f.disabled || !cell.enabled {
                            node.set_disabled();
                        } else {
                            focusable(&mut node, &mut actions, id, f.index, 0);
                            act(
                                &mut node,
                                &mut actions,
                                id,
                                A11yAction::Click,
                                FormAct::Activate {
                                    field: f.index,
                                    sub: cell.flat,
                                },
                            );
                        }
                        kids.push(id);
                        nodes.push((id, node));
                    }
                    group.set_children(kids);
                    nodes.push((fid, group));
                    root_children.push(fid);
                }
                KindSnap::List {
                    items,
                    body,
                    scrollable,
                } => {
                    let mut list = Node::new(Role::ListBox);
                    list.set_bounds(bounds(*body));
                    if f.disabled {
                        list.set_disabled();
                    } else if *scrollable {
                        act(
                            &mut list,
                            &mut actions,
                            fid,
                            A11yAction::ScrollUp,
                            FormAct::ScrollList {
                                field: f.index,
                                down: false,
                            },
                        );
                        act(
                            &mut list,
                            &mut actions,
                            fid,
                            A11yAction::ScrollDown,
                            FormAct::ScrollList {
                                field: f.index,
                                down: true,
                            },
                        );
                    }
                    let mut kids = Vec::new();
                    // The visible rows are a window into the item sequence; the
                    // selected item's index among them is what focus maps to.
                    for (vi, item) in items.iter().enumerate() {
                        let id = sub_id(base, f.index, vi);
                        let mut option = Node::new(Role::ListBoxOption);
                        let name = if item.hint.is_empty() {
                            item.name.clone()
                        } else {
                            format!("{} {}", item.name, item.hint)
                        };
                        option.set_label(name);
                        option.set_bounds(bounds(item.rect));
                        // Set on every row: an absent selected property means the
                        // row exposes no SelectionItem pattern, and a client cannot
                        // even ask to select it (found by the step-2b probe).
                        option.set_selected(item.selected);
                        if item.heading || f.disabled {
                            option.set_disabled();
                        } else {
                            focusable(&mut option, &mut actions, id, f.index, 0);
                            act(
                                &mut option,
                                &mut actions,
                                id,
                                A11yAction::Click,
                                FormAct::Activate {
                                    field: f.index,
                                    sub: item.index,
                                },
                            );
                        }
                        kids.push(id);
                        nodes.push((id, option));
                    }
                    list.set_children(kids);
                    nodes.push((fid, list));
                    root_children.push(fid);
                }
                KindSnap::Check { label, on, control } => {
                    let mut node = Node::new(Role::CheckBox);
                    node.set_label(label.clone());
                    node.set_bounds(bounds(*control));
                    node.set_toggled(if *on { Toggled::True } else { Toggled::False });
                    operable(&mut node, &mut actions, fid, f);
                    if !f.disabled {
                        act(
                            &mut node,
                            &mut actions,
                            fid,
                            A11yAction::Click,
                            FormAct::Activate {
                                field: f.index,
                                sub: 0,
                            },
                        );
                    }
                    nodes.push((fid, node));
                    root_children.push(fid);
                }
                KindSnap::Input {
                    label,
                    hint,
                    text,
                    caret,
                    anchor,
                    control,
                } => {
                    let mut node = Node::new(Role::TextInput);
                    // The label is the name; where it is empty the placeholder
                    // hint is the only human-readable descriptor the box has.
                    let name = if label.is_empty() { hint } else { label };
                    if !name.is_empty() {
                        node.set_label(name.clone());
                    }
                    node.set_bounds(bounds(*control));
                    node.set_value(text.clone());
                    operable(&mut node, &mut actions, fid, f);
                    if !f.disabled {
                        act(
                            &mut node,
                            &mut actions,
                            fid,
                            A11yAction::SetValue,
                            FormAct::SetText { field: f.index },
                        );
                        act(
                            &mut node,
                            &mut actions,
                            fid,
                            A11yAction::SetTextSelection,
                            FormAct::SetTextSelection { field: f.index },
                        );
                    }
                    // The text pattern speaks through a TextRun child: the
                    // input itself only points at it. Single-line inputs have
                    // exactly one run covering the whole text.
                    let run = sub_id(base, f.index, 0);
                    let mut run_node = Node::new(Role::TextRun);
                    run_node.set_value(text.clone());
                    run_node.set_bounds(bounds(*control));
                    let lens: Vec<u8> = text.chars().map(|c| c.len_utf8() as u8).collect();
                    run_node.set_character_lengths(lens);
                    // Word starts are u8-indexed; past 255 characters the list
                    // cannot represent the text's real boundaries, and wrong
                    // word navigation is worse than none — the property is
                    // optional, so it is simply absent then.
                    let starts = super::super::text_input::word_starts(text);
                    if starts.iter().all(|&i| i <= u8::MAX as usize) {
                        run_node
                            .set_word_starts(starts.iter().map(|&i| i as u8).collect::<Vec<u8>>());
                    }
                    let at = |character_index| accesskit::TextPosition {
                        node: run,
                        character_index,
                    };
                    node.set_text_selection(accesskit::TextSelection {
                        anchor: at(anchor.unwrap_or(*caret)),
                        focus: at(*caret),
                    });
                    node.set_children(vec![run]);
                    nodes.push((fid, node));
                    nodes.push((run, run_node));
                    root_children.push(fid);
                }
                KindSnap::Buttons(bs) => {
                    for (k, (label, r, enabled)) in bs.iter().enumerate() {
                        let id = sub_id(base, f.index, k);
                        let mut node = Node::new(Role::Button);
                        node.set_label(label.clone());
                        node.set_bounds(bounds(*r));
                        if *enabled && !f.disabled {
                            focusable(&mut node, &mut actions, id, f.index, k);
                            act(
                                &mut node,
                                &mut actions,
                                id,
                                A11yAction::Click,
                                FormAct::Activate {
                                    field: f.index,
                                    sub: k,
                                },
                            );
                        } else {
                            node.set_disabled();
                        }
                        nodes.push((id, node));
                        root_children.push(id);
                    }
                }
                KindSnap::Progress {
                    label,
                    frac,
                    control,
                } => {
                    let mut node = Node::new(Role::ProgressIndicator);
                    if !label.is_empty() {
                        node.set_label(label.clone());
                    }
                    node.set_bounds(bounds(*control));
                    node.set_numeric_value(f64::from(*frac) * 100.0);
                    node.set_min_numeric_value(0.0);
                    node.set_max_numeric_value(100.0);
                    nodes.push((fid, node));
                    root_children.push(fid);
                }
            }
        }

        // Focus: the form's focus stop, translated to a node. Composite widgets
        // focus their selected child (the ARIA pattern); a missing or hidden
        // focus target stays `None` rather than pointing nowhere — the caller
        // decides what that means (the settings window falls back to its root,
        // an embedding tree to whatever held focus before).
        let mut focus = None;
        if let Some((fi, sub)) = snap.focus {
            focus = snap
                .fields
                .iter()
                .find(|f| f.index == fi)
                .and_then(|f| match &f.kind {
                    KindSnap::Buttons(bs) => {
                        let enabled = bs.get(sub).is_some_and(|(_, _, on)| *on);
                        (enabled && !f.disabled).then(|| sub_id(base, fi, sub))
                    }
                    KindSnap::Choice { selected, .. } => Some(sub_id(base, fi, *selected)),
                    KindSnap::Segments { cells, cursor, .. } => cells
                        .iter()
                        .find(|c| c.flat == *cursor)
                        .or_else(|| cells.first())
                        .map(|c| sub_id(base, fi, c.flat)),
                    KindSnap::List { items, .. } => Some(
                        items
                            .iter()
                            .position(|item| item.selected)
                            .map(|vi| sub_id(base, fi, vi))
                            .unwrap_or(fid_of(base, f)),
                    ),
                    _ => Some(fid_of(base, f)),
                });
        }

        FormNodes {
            nodes,
            actions,
            top: root_children,
            focus,
        }
    }

    /// Build the full tree for a form snapshot — a window of its own, which is
    /// what the settings window is. Tool panels embedded in the main window's
    /// tree use [`nodes_for`] instead and splice the result under their own
    /// container.
    pub fn build(snap: &FormSnapshot) -> BuiltTree<FormAct> {
        let mut built = nodes_for(snap, 0);
        let mut root = Node::new(Role::Window);
        root.set_label(snap.title.clone());
        root.set_children(built.top);
        built.nodes.push((ROOT, root));
        BuiltTree {
            update: TreeUpdate {
                nodes: built.nodes,
                tree: Some(TreeInfo::new(ROOT)),
                tree_id: TreeId::ROOT,
                focus: built.focus.unwrap_or(ROOT),
            },
            actions: built.actions,
        }
    }

    fn fid_of(base: u64, f: &FieldSnap) -> NodeId {
        field_id(base, f.index)
    }

    /// Shared tail for the single-control fields: disabled ones just say so,
    /// operable ones get the focus wiring.
    fn operable(
        node: &mut Node,
        actions: &mut Vec<(NodeId, A11yAction, FormAct)>,
        id: NodeId,
        f: &FieldSnap,
    ) {
        if f.disabled {
            node.set_disabled();
        } else {
            focusable(node, actions, id, f.index, 0);
        }
    }
}

/// Tree builder for forms, uniformly named on every build so unconditional call
/// sites can pass it to `Host::new` — same arrangement as `crate::a11y::build_main`.
#[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
pub fn build_form(snap: &FormSnapshot) -> crate::a11y::BuiltTree<FormAct> {
    tree::build(snap)
}

/// The fallback: no construction half on this build, and the stub host never
/// invokes the builder it is handed.
#[cfg(not(all(feature = "a11y", any(windows, target_os = "macos"))))]
pub fn build_form(_snap: &FormSnapshot) {}

#[cfg(all(test, feature = "a11y", any(windows, target_os = "macos")))]
mod tests;
