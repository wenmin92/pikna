//! Interactive modal dialog integration on [`App`] (Issue #83).
//!
//! Owns pointer hover/press state, keyboard focus navigation, mouse isolation,
//! painting on the top-most window layer, and accessibility snapshot extraction
//! for [`Modal`] dialogs (`Unsaved`, `UpdateNewer`, `UpdateFailed`).

use winit::event::{ElementState, MouseButton};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, NamedKey};
use winit::window::CursorIcon;

use super::editing::Modal;
use super::{App, Drag};
use crate::i18n::{tr, tr_fmt};
use crate::ui::canvas::Canvas;
use crate::ui::modal::{self as ui, ButtonSpec, Content, Layout, Look};
use crate::ui::text::Text;

/// Transient UI state for the currently open modal dialog.
#[derive(Default)]
pub(super) struct State {
    pub(super) look: Look,
    pub(super) layout: Option<Layout>,
    em: u32,
}

impl State {
    /// Reset state when opening or closing a modal.
    pub(super) fn reset(&mut self) {
        self.look = Look::default();
        self.layout = None;
    }

    /// Clear transient pointer hover/down state (e.g. cursor left or focus lost).
    pub(super) fn forget_pointer(&mut self) {
        self.look.hover = None;
        self.look.down = None;
    }

    /// Paint the modal over the full window canvas and cache its layout for
    /// hit-testing and accessibility.
    pub(super) fn paint(
        &mut self,
        c: &mut Canvas,
        text: &mut Text,
        em: u32,
        content: Option<&Content>,
    ) {
        let Some(content) = content else {
            self.layout = None;
            return;
        };
        let win = (c.w as i32, c.h as i32);
        let Some(layout) = ui::layout(text, em, win, content) else {
            self.layout = None;
            return;
        };
        if !layout.buttons.is_empty() && self.look.focus >= layout.buttons.len() {
            self.look.focus = 0;
        }
        ui::draw(c, text, em, &layout, content.accent, self.look);
        self.em = em;
        self.layout = Some(layout);
    }

    /// Extract the painted modal for the accessibility tree.
    #[cfg_attr(
        not(all(feature = "a11y", any(windows, target_os = "macos"))),
        allow(dead_code)
    )]
    pub(super) fn a11y_snap(&self) -> Option<crate::a11y::ModalSnap> {
        use crate::a11y::{ModalButtonSnap, ModalSnap};
        let layout = self.layout.as_ref()?;
        let body = layout
            .body
            .iter()
            .map(|l| l.s.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let buttons = layout
            .buttons
            .iter()
            .map(|b| {
                let name = if b.key.is_empty() {
                    b.label.clone()
                } else {
                    format!("{} ({})", b.label, b.key)
                };
                ModalButtonSnap {
                    name,
                    rect: (b.rect.x, b.rect.y, b.rect.w, b.rect.h),
                }
            })
            .collect();
        Some(ModalSnap {
            title: layout.title.s.clone(),
            body,
            rect: (layout.card.x, layout.card.y, layout.card.w, layout.card.h),
            buttons,
            focus: self.look.focus,
        })
    }
}

/// How many action buttons a modal variant exposes.
fn button_count(modal: &Modal) -> usize {
    match modal {
        Modal::Unsaved(_) => 3,
        Modal::UpdateNewer(_) | Modal::UpdateFailed(_) => 2,
    }
}

impl App {
    /// Open a modal dialog, resetting its interaction state and cancelling any
    /// in-progress canvas drag or pointer highlight underneath.
    pub(super) fn open_modal(&mut self, modal: Modal) {
        self.modal = Some(modal);
        self.modal_ui.reset();
        self.drag = Drag::Idle;
        self.welcome.forget_pointer();
        self.finish_corner_resize();
        self.cancel_band();
        self.request_redraw();
    }

    /// Close the modal dialog and clear its cached geometry and pointer cursor.
    pub(super) fn clear_modal(&mut self) {
        self.modal = None;
        self.modal_ui.reset();
        if self.cursor_icon == CursorIcon::Pointer {
            self.set_cursor_icon(CursorIcon::Default);
        }
    }

    /// Build owned localized content for the currently active modal, if any.
    pub(super) fn modal_content(&self) -> Option<Content> {
        let modal = self.modal.as_ref()?;
        let theme = self.theme();
        let content = match modal {
            Modal::Unsaved(_) => Content {
                title: tr("有未保存的修改").into(),
                body: tr("这张图已经被编辑，还没有保存。").into(),
                accent: theme.accent,
                buttons: vec![
                    ButtonSpec {
                        label: tr("另存为…").into(),
                        key: "S".into(),
                        primary: true,
                    },
                    ButtonSpec {
                        label: tr("放弃修改").into(),
                        key: "D".into(),
                        primary: false,
                    },
                    ButtonSpec {
                        label: tr("取消").into(),
                        key: "Esc".into(),
                        primary: false,
                    },
                ],
            },
            Modal::UpdateNewer(tag) => Content {
                title: tr_fmt!("发现新版本 {tag}", tag = tag),
                body: tr_fmt!("当前版本 {current}", current = env!("CARGO_PKG_VERSION")),
                accent: theme.accent,
                buttons: vec![
                    ButtonSpec {
                        label: tr("打开下载页").into(),
                        key: "Enter".into(),
                        primary: true,
                    },
                    ButtonSpec {
                        label: tr("知道了").into(),
                        key: "Esc".into(),
                        primary: false,
                    },
                ],
            },
            Modal::UpdateFailed(why) => Content {
                title: tr("检查更新失败").into(),
                body: why.clone(),
                accent: theme.accent_error,
                buttons: vec![
                    ButtonSpec {
                        label: tr("打开 Releases 页").into(),
                        key: "Enter".into(),
                        primary: true,
                    },
                    ButtonSpec {
                        label: tr("知道了").into(),
                        key: "Esc".into(),
                        primary: false,
                    },
                ],
            },
        };
        Some(content)
    }

    fn modal_hit(&self) -> Option<usize> {
        self.modal.as_ref()?;
        self.modal_ui.layout.as_ref()?.hit(self.cursor_px())
    }

    /// Handle pointer movement while a modal is open. Returns `true` when the
    /// modal consumed the event (blocking everything behind the scrim).
    pub(super) fn modal_cursor_moved(&mut self) -> bool {
        if self.modal.is_none() {
            return false;
        }
        let hover = self.modal_hit();
        let icon = if hover.is_some() {
            CursorIcon::Pointer
        } else {
            CursorIcon::Default
        };
        self.set_cursor_icon(icon);
        if self.modal_ui.look.hover != hover {
            self.modal_ui.look.hover = hover;
            self.request_redraw();
        }
        true
    }

    /// Handle mouse buttons while a modal is open. Returns `true` when consumed.
    pub(super) fn modal_mouse(
        &mut self,
        el: &ActiveEventLoop,
        state: ElementState,
        button: MouseButton,
    ) -> bool {
        if self.modal.is_none() {
            return false;
        }
        if button != MouseButton::Left {
            return true;
        }
        match state {
            ElementState::Pressed => {
                let hit = self.modal_hit();
                self.modal_ui.look.down = hit;
                if let Some(idx) = hit {
                    self.modal_ui.look.focus = idx;
                }
                self.request_redraw();
            }
            ElementState::Released => {
                let down = self.modal_ui.look.down.take();
                self.request_redraw();
                if let Some(idx) = down {
                    if self.modal_hit() == Some(idx) {
                        self.activate_modal_button(el, idx);
                    }
                }
            }
        }
        true
    }

    /// Swallow wheel events while a modal is open so the canvas does not zoom/page.
    pub(super) fn modal_wheel(&self) -> bool {
        self.modal.is_some()
    }

    /// Handle keyboard input while a modal is open: preserves all original
    /// shortcuts (`S`/`D`/`N`/`C`/`Enter`/`Esc`) and adds Tab/arrow focus travel.
    pub(super) fn on_modal_key(&mut self, el: &ActiveEventLoop, key: &Key) {
        let Some(modal) = self.modal.clone() else {
            return;
        };
        let count = button_count(&modal);
        match key {
            Key::Named(NamedKey::Tab) => {
                let step = if self.mods.shift_key() { count - 1 } else { 1 };
                self.modal_ui.look.focus = (self.modal_ui.look.focus + step) % count;
                self.modal_ui.look.focus_visible = true;
                self.request_redraw();
                return;
            }
            Key::Named(NamedKey::ArrowRight | NamedKey::ArrowDown) => {
                self.modal_ui.look.focus = (self.modal_ui.look.focus + 1) % count;
                self.modal_ui.look.focus_visible = true;
                self.request_redraw();
                return;
            }
            Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowUp) => {
                self.modal_ui.look.focus = (self.modal_ui.look.focus + count - 1) % count;
                self.modal_ui.look.focus_visible = true;
                self.request_redraw();
                return;
            }
            Key::Named(NamedKey::Enter | NamedKey::Space) => {
                let idx = self.modal_ui.look.focus.min(count.saturating_sub(1));
                self.activate_modal_button(el, idx);
                return;
            }
            Key::Named(NamedKey::Escape) => {
                self.dismiss_modal();
                return;
            }
            _ => {}
        }
        match modal {
            Modal::Unsaved(what) => {
                if let Key::Character(c) = key {
                    match c.as_str() {
                        "s" | "S" => self.modal_save(what),
                        "d" | "D" | "n" | "N" => self.modal_discard(el, what),
                        "c" | "C" => self.dismiss_modal(),
                        _ => {}
                    }
                }
            }
            Modal::UpdateNewer(_) | Modal::UpdateFailed(_) => {
                if let Key::Character(c) = key {
                    if matches!(c.as_str(), "c" | "C") {
                        self.dismiss_modal();
                    }
                }
            }
        }
    }

    /// Execute the action corresponding to button `idx` on the active modal.
    pub(super) fn activate_modal_button(&mut self, el: &ActiveEventLoop, idx: usize) {
        match self.modal.clone() {
            Some(Modal::Unsaved(what)) => match idx {
                0 => self.modal_save(what),
                1 => self.modal_discard(el, what),
                2 => self.dismiss_modal(),
                _ => {}
            },
            Some(Modal::UpdateNewer(tag)) => match idx {
                0 => self.modal_open_url(&crate::update::tag_page(&tag)),
                1 => self.dismiss_modal(),
                _ => {}
            },
            Some(Modal::UpdateFailed(_)) => match idx {
                0 => self.modal_open_url(crate::update::RELEASES_PAGE),
                1 => self.dismiss_modal(),
                _ => {}
            },
            None => {}
        }
    }

    /// Accessibility action handler for modal buttons.
    #[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
    pub(super) fn modal_a11y_act(&mut self, el: &ActiveEventLoop, act: crate::a11y::ModalAct) {
        let Some(modal) = self.modal.as_ref() else {
            return;
        };
        let count = button_count(modal);
        match act {
            crate::a11y::ModalAct::Click(idx) if idx < count => {
                self.activate_modal_button(el, idx);
            }
            crate::a11y::ModalAct::Focus(idx) if idx < count => {
                self.modal_ui.look.focus = idx;
                self.modal_ui.look.focus_visible = true;
                self.request_redraw();
            }
            _ => {}
        }
    }

    /// Accessibility snapshot of the active modal, if laid out on screen.
    pub(super) fn modal_a11y_snap(&self) -> Option<crate::a11y::ModalSnap> {
        self.modal.as_ref()?;
        self.modal_ui.a11y_snap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::editing::Pending;
    use crate::ui::theme::DARK;

    #[test]
    fn button_counts_match_modal_variants() {
        assert_eq!(button_count(&Modal::Unsaved(Pending::Exit)), 3);
        assert_eq!(button_count(&Modal::UpdateNewer("v0.2.0".into())), 2);
        assert_eq!(button_count(&Modal::UpdateFailed("timeout".into())), 2);
    }

    #[test]
    fn state_paint_caches_layout_and_extracts_a11y_snapshot() {
        let mut text = Text::new();
        if !text.available() {
            return;
        }
        let mut state = State::default();
        let content = Content {
            title: "有未保存的修改".into(),
            body: "这张图已经被编辑，还没有保存。".into(),
            accent: DARK.accent,
            buttons: vec![
                ButtonSpec {
                    label: "另存为…".into(),
                    key: "S".into(),
                    primary: true,
                },
                ButtonSpec {
                    label: "放弃修改".into(),
                    key: "D".into(),
                    primary: false,
                },
                ButtonSpec {
                    label: "取消".into(),
                    key: "Esc".into(),
                    primary: false,
                },
            ],
        };
        let mut buf = vec![0xFF1B_1B1Bu32; 800 * 600];
        let mut canvas = Canvas::with_theme(&mut buf, 800, 600, &DARK);
        state.look.focus = 1;
        state.paint(&mut canvas, &mut text, 14, Some(&content));
        let snap = state.a11y_snap().expect("snapshot after paint");
        assert_eq!(snap.title, "有未保存的修改");
        assert_eq!(snap.focus, 1);
        assert_eq!(snap.buttons.len(), 3);
        assert_eq!(snap.buttons[0].name, "另存为… (S)");
        assert_eq!(snap.buttons[1].name, "放弃修改 (D)");
        assert_eq!(snap.buttons[2].name, "取消 (Esc)");
        state.reset();
        assert!(state.a11y_snap().is_none());
    }
}
