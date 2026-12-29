//! Accessibility glue on the app side (Issue #35): feeding the custom-drawn UI
//! into the tree that [`crate::a11y`] builds, and routing action requests back
//! into the same `run` the mouse and keyboard use — no parallel logic path.

#[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
use winit::event_loop::ActiveEventLoop;

use super::App;
use crate::a11y::{button_name, ButtonSpec, Snapshot};
use crate::ui::toolbar;

impl App {
    /// Gather whatever the tree says about the window right now. Pure reading;
    /// called at the end of every redraw, so keep it cheap (it is: a title format
    /// and a handful of small strings).
    fn a11y_snapshot(&mut self) -> Snapshot {
        let (w, h) = self
            .window
            .as_ref()
            .map(|win| {
                let s = win.inner_size();
                (s.width as i32, s.height as i32)
            })
            .unwrap_or((0, 0));

        // The gallery first: when the wall covers the window the canvas, the
        // strip and the toolbar are NOT on screen — their nodes would lie.
        // (Its grid math goes through the font metrics, hence the &mut self.)
        let gallery = self.gallery_a11y_snap();
        let covered = gallery.is_some();
        // The strip answers for itself (off, empty, covered) — visibility
        // honesty is inside its extraction, mirroring the paint path.
        let strip = self.strip_a11y_snap();

        // The toolbar reports itself only while it is on screen: it is a mouse
        // affordance (pointer to the top edge), and the keyboard path to the same
        // actions is the hotkeys, not the bar. Mirroring visibility keeps the tree
        // honest about what can be pointed at.
        let mut buttons = Vec::new();
        let mut bar_h = 0;
        if self.chrome.showing() && !covered {
            let em = self.em();
            let look = self.toolbar_look();
            let bar = look.bar();
            let lay = toolbar::layout_for(bar, w, em);
            bar_h = lay.bar_h;
            let (row, tail) = bar.buttons();
            for cell in &lay.cells {
                let face = row
                    .iter()
                    .chain(tail.iter())
                    .find(|(a, _)| *a == cell.action)
                    .map(|(_, f)| *f);
                let Some(face) = face else { continue };
                let Some(name) = button_name(cell.action, face) else {
                    continue;
                };
                buttons.push(ButtonSpec {
                    action: cell.action,
                    name,
                    x: cell.x,
                    w: cell.w,
                    enabled: look.enabled(cell.action),
                });
            }
        }

        // What the picture is: the same words the title bar would carry, had the
        // window one. A failed open is the one case where the message is the
        // content — it must not stay invisible to a screen reader.
        let canvas_alt = if covered {
            None
        } else if let Some((title, why)) = &self.error {
            Some(format!("{title}: {why}"))
        } else {
            match (&self.pic, self.list.current()) {
                (Some(pic), Some(src)) => Some(format!("{} {}", src.label(), pic.info)),
                _ => None,
            }
        };
        let area = self.pic_area();
        let canvas_rect = (
            area.x.round() as i32,
            area.y.round() as i32,
            area.w.round() as i32,
            area.h.round() as i32,
        );

        let status = self.bars().and_then(|bars| {
            if !bars.status || covered {
                return None;
            }
            let left = bars.left.map(|(text, _)| text).unwrap_or_default();
            Some((left, bars.right))
        });
        let status_rect = if status.is_some() {
            let sh = crate::ui::status::height(self.em());
            (0, h - sh, w, sh)
        } else {
            (0, 0, 0, 0)
        };

        // The popup menu reports itself only while open — it is transient by
        // nature, and the tree mirrors exactly what is on screen.
        let menu = self
            .popup
            .as_ref()
            .map(|popup| popup.menu.snap(&popup.actions));

        // The open tool panel: every tool is one form, so the form extraction
        // covers the whole family at once — resize, crop, watermark, convert,
        // the palette, all of them. A form living in its own shell is exposed by
        // that shell's tree instead, never twice.
        let tool = if self.tool_in_own_window() {
            None
        } else {
            self.tool
                .as_ref()
                .map(|tool| tool.form.a11y_snapshot(tool.form.title()))
        };

        // The welcome card lives in the empty window only; the painted layout
        // is the one honest source, so the tree says exactly what is on screen.
        let welcome = if self.welcome_shown() {
            self.welcome.a11y_snap()
        } else {
            None
        };

        let modal = self.modal_a11y_snap();

        Snapshot {
            title: self.title(),
            w,
            toolbar: buttons,
            bar_h,
            canvas_alt,
            canvas_rect,
            status,
            status_rect,
            menu,
            tool,
            welcome,
            gallery,
            strip,
            modal,
        }
    }

    /// Push the tree if what it should say changed since the last push. Runs at the
    /// end of redraw: redraws happen exactly when the visible state does, which is
    /// a superset of when the semantic state does — the change detection inside
    /// `Host::sync` filters the rest.
    pub(super) fn a11y_sync(&mut self) {
        if !crate::a11y::HOST_ACTIVE {
            return;
        }
        let snap = self.a11y_snapshot();
        if let Some(host) = &mut self.a11y {
            host.sync(snap);
        }
    }

    /// An accessibility event came through the event loop: initial-tree request,
    /// action request, or the client going away. Routed by window: the settings
    /// window's adapter shares this one channel with the main window's.
    #[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
    pub(super) fn on_a11y_event(&mut self, el: &ActiveEventLoop, ev: accesskit_winit::Event) {
        use accesskit_winit::WindowEvent as A11yEvent;
        if self.is_settings_window(ev.window_id) {
            return self.settings_a11y_event(ev.window_event);
        }
        if self.is_tool_window(ev.window_id) {
            return self.tool_a11y_event(ev.window_event);
        }
        let Some(host) = &mut self.a11y else { return };
        match ev.window_event {
            A11yEvent::InitialTreeRequested => host.initial_tree_requested(),
            A11yEvent::AccessibilityDeactivated => host.deactivated(),
            A11yEvent::ActionRequested(req) => {
                // No pre-filtering by action type: the registry holds exactly
                // the (node, action) pairs the tree advertised at build time,
                // so whatever resolves is by construction something the node
                // genuinely supports — anything unadvertised is already None.
                let Some(act) = host.action_for(req.target_node, req.action) else {
                    return;
                };
                match act {
                    crate::a11y::MainAct::App(action) => {
                        // While the menu is open only its rows advertise clicks,
                        // so a resolved action is a chosen menu item: the mouse
                        // path closes the menu before running the choice, and so
                        // do we.
                        if self.popup.is_some() {
                            self.close_popup();
                        }
                        self.run(el, action);
                    }
                    crate::a11y::MainAct::Tool(form_act) => {
                        // The same translation the settings window dispatches
                        // through, feeding the same convergence point the
                        // keyboard's form events reach (host.rs `tool_event`).
                        let Some(tool) = self.tool.as_mut() else {
                            return;
                        };
                        let ev =
                            crate::ui::form::a11y::act(&mut tool.form, form_act, req.data.as_ref());
                        self.tool_event(ev);
                        self.request_redraw();
                    }
                    crate::a11y::MainAct::Welcome(welcome_act) => {
                        // The card's own methods — the very ones its mouse
                        // clicks end up in (welcome.rs).
                        use crate::a11y::WelcomeAct;
                        match welcome_act {
                            WelcomeAct::OpenRecent(row) => self.welcome_open_recent(el, row),
                            WelcomeAct::ClearRecent => self.welcome_clear_recent(),
                            WelcomeAct::PickPreset(preset) => self.welcome_pick_preset(preset),
                        }
                        self.request_redraw();
                    }
                    crate::a11y::MainAct::Gallery(gallery_act) => {
                        self.gallery_a11y_act(el, gallery_act);
                    }
                    crate::a11y::MainAct::Strip(crate::a11y::StripAct::Jump(i)) => {
                        // The strip mouse click, atomically — unsaved edits
                        // ask first, exactly as with every navigation. A stale
                        // index (the list reshuffled since the tree was built)
                        // is a silent no-op inside, never a panic.
                        if i < self.list.len() {
                            self.goto_file(el, i);
                        }
                    }
                    crate::a11y::MainAct::Modal(modal_act) => {
                        self.modal_a11y_act(el, modal_act);
                    }
                }
            }
        }
    }
}
