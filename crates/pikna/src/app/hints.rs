//! Mode shortcut hint card integration on [`App`] (Issue #84).
//!
//! Computes context-sensitive shortcut badges for the active editing/viewing
//! mode, keeps the card positioned in canvas coordinates above any bottom bar,
//! and handles click/keyboard toggling without leaking clicks onto the canvas.

use winit::window::CursorIcon;

use super::App;
use crate::compare::Compare;
use crate::i18n::tr;
use crate::ui::canvas::Canvas;
use crate::ui::hints::{self as ui, Content, HintItem, Layout, Look};
use crate::ui::text::Text;
use crate::ui::toolbar::Action;

/// Transient layout and toggle state for the mode shortcut hint card.
#[derive(Default)]
pub(super) struct State {
    pub(super) collapsed: bool,
    look: Look,
    layout: Option<Layout>,
    /// Vertical offset of the canvas slice in window coordinates (`rows.start`).
    row_offset: i32,
}

impl State {
    /// Hide the cached geometry when no mode card is displayed.
    pub(super) fn hide(&mut self) {
        self.layout = None;
        self.look = Look::default();
    }

    /// Clear hover/down state on window leave or focus loss.
    pub(super) fn forget_pointer(&mut self) {
        self.look = Look::default();
    }

    /// Toggle between expanded shortcut list and compact collapsed pill.
    pub(super) fn toggle(&mut self) {
        self.collapsed = !self.collapsed;
        self.look.down = false;
    }

    /// Paint the hint card onto the canvas slice starting at `row_offset`
    /// window pixels from the top, leaving `bottom_clearance` above its bottom.
    pub(super) fn paint(
        &mut self,
        c: &mut Canvas,
        text: &mut Text,
        em: u32,
        row_offset: i32,
        bottom_clearance: i32,
        content: Option<&Content>,
    ) {
        let Some(content) = content else {
            self.hide();
            return;
        };
        let size = (c.w as i32, c.h as i32);
        let Some(layout) = ui::layout(text, em, size, bottom_clearance, content) else {
            self.hide();
            return;
        };
        ui::draw(c, text, em, &layout, self.look);
        self.row_offset = row_offset;
        self.layout = Some(layout);
    }

    fn to_local(&self, win_pos: (i32, i32)) -> (i32, i32) {
        (win_pos.0, win_pos.1 - self.row_offset)
    }

    fn hit_toggle(&self, win_pos: (i32, i32)) -> bool {
        self.layout
            .as_ref()
            .is_some_and(|l| l.hit_toggle(self.to_local(win_pos)))
    }

    fn contains(&self, win_pos: (i32, i32)) -> bool {
        self.layout
            .as_ref()
            .is_some_and(|l| l.contains(self.to_local(win_pos)))
    }
}

impl App {
    /// Build context-sensitive shortcut hints for the active mode, if any.
    pub(super) fn mode_hints_content(&self) -> Option<Content> {
        // Hide while full help, info sheet, gallery, side-by-side, or modal covers the view.
        if self.help.is_some()
            || self.sheet.is_some()
            || self.gallery.is_some()
            || self.sideby.is_some()
            || self.modal.is_some()
            || self.pic.is_none()
        {
            return None;
        }
        let (mut title, items) = if let Some(tool) = &self.tool {
            tool.mode_hints()?
        } else if self.picker {
            (
                tr("取色快捷键").into(),
                vec![
                    HintItem::new(tr("左键"), tr("复制颜色")),
                    HintItem::new(
                        self.keymap
                            .hint(Action::PickColor)
                            .unwrap_or_else(|| "K".into()),
                        tr("退出取色"),
                    ),
                    HintItem::new("Esc", tr("退出")),
                ],
            )
        } else if self.compare.is_comparing() {
            let mut items = vec![
                HintItem::new(
                    self.keymap
                        .hint(Action::Compare)
                        .unwrap_or_else(|| "D".into()),
                    tr("切换视图"),
                ),
                HintItem::new(
                    self.keymap
                        .hint(Action::SetReference)
                        .unwrap_or_else(|| "Shift+D".into()),
                    tr("设为参照"),
                ),
            ];
            if self.compare == Compare::Split {
                items.insert(0, HintItem::new(tr("拖动中线"), tr("调整分屏")));
            }
            if self.reference.is_some() {
                items.push(HintItem::new(
                    self.keymap
                        .hint(Action::ClearReference)
                        .unwrap_or_else(|| "Alt+D".into()),
                    tr("取消参照"),
                ));
            }
            (tr("对比快捷键").into(), items)
        } else {
            return None;
        };

        let is_annotate = self
            .tool
            .as_ref()
            .is_some_and(super::tools::Tool::is_annotate);
        let zoom_pct = is_annotate.then(|| self.zoom_percent());
        if let Some(pct) = &zoom_pct {
            title = format!("{title} · {pct}");
        }
        let toggle_label = if self.hints.collapsed {
            match &zoom_pct {
                Some(pct) => format!("{} · {pct}", tr("? 快捷键")),
                None => tr("? 快捷键").into(),
            }
        } else {
            tr("? 隐藏").into()
        };
        Some(Content {
            title,
            toggle_label,
            items,
            collapsed: self.hints.collapsed,
        })
    }

    /// Toggle visibility of the mode shortcut hint card.
    pub(super) fn toggle_mode_hints(&mut self) {
        self.hints.toggle();
        self.request_redraw();
    }

    /// Update hover state for the hint card toggle. Returns `true` when pointer
    /// is over the toggle button so the canvas cursor stays a hand pointer.
    pub(super) fn hints_moved(&mut self) -> bool {
        if !matches!(self.drag, super::Drag::Idle)
            || self
                .tool
                .as_ref()
                .is_some_and(super::tools::Tool::canvas_dragging)
        {
            return false;
        }
        let over_toggle = self.hints.hit_toggle(self.cursor_px());
        if self.hints.look.hover != over_toggle {
            self.hints.look.hover = over_toggle;
            self.request_redraw();
        }
        if over_toggle {
            self.set_cursor_icon(CursorIcon::Pointer);
            true
        } else {
            false
        }
    }

    /// Intercept left-press on the hint card so clicking it never starts a
    /// canvas brush stroke or drag.
    pub(super) fn hints_pressed(&mut self) -> bool {
        let pos = self.cursor_px();
        if self.hints.hit_toggle(pos) {
            self.hints.look.down = true;
            self.request_redraw();
            return true;
        }
        self.hints.contains(pos)
    }

    /// Finish a click on the hint card toggle.
    pub(super) fn hints_released(&mut self) -> bool {
        if !self.hints.look.down {
            return false;
        }
        self.hints.look.down = false;
        if self.hints.hit_toggle(self.cursor_px()) {
            self.hints.toggle();
        }
        self.request_redraw();
        true
    }
}
