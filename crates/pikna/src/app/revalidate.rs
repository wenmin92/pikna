//! The background half of cache validation (serve first, check later — issue #73).
//!
//! A cache hit no longer validates on the spot: one stat on a network drive down is one
//! twenty-something-second SMB timeout, which on the UI thread means one freeze per flip —
//! worse, the failed stat masqueraded as "the file changed" and killed the already decoded
//! entry, so flipping back showed an error instead of the picture (see `cache::unvalidated`).
//! Hits now serve as-is and validation moves to the background thread here: only a stat that
//! answers and disagrees with the stamp proves the file changed — then the entry is dropped
//! and the picture re-decoded; a stat that cannot answer (network down, file gone, no way to
//! tell) concludes nothing, because the picture on screen is already the best answer at hand.

use super::App;
use crate::cache::Stamp;
use crate::source::Source;

impl App {
    /// Send a background validation after the entry just served optimistically: only a stat
    /// that answers and disagrees with `stamp` proves the file changed — that verdict is pushed
    /// into `validation_results` for the event loop to collect. A stat that cannot answer
    /// (network down or file gone) decides nothing. Never spawns twice for the same source.
    pub(super) fn validate_freshness(&mut self, src: &Source, stamp: Stamp) {
        // Pasted pictures have no file behind them: the stamp was always going to be None
        if src.container().is_none() {
            return;
        }
        {
            let Ok(mut flying) = self.validating.lock() else {
                return;
            };
            if !flying.insert(src.clone()) {
                return;
            }
        }
        let key = src.clone();
        let inflight = self.validating.clone();
        let results = self.validation_results.clone();
        let proxy = self.proxy.clone();
        let spawned = std::thread::Builder::new()
            .name("pikna-validate".into())
            .spawn(move || {
                // Answered and disagrees: really changed. Answered the same or cannot
                // answer at all (network down and file gone look identical): nothing —
                // rather keep a stale entry than kill a perfectly good one on a verdict
                // that cannot exist
                let verdict = crate::cache::changed_since(&stamp, &key).then_some(());
                if let Ok(mut flying) = inflight.lock() {
                    flying.remove(&key);
                }
                if verdict.is_some() {
                    if let Ok(mut guard) = results.lock() {
                        guard.push((key, stamp));
                    }
                    let _ = proxy.send_event(crate::app::UserEvent::Validated);
                }
            });
        if spawned.is_err() {
            // No thread, no validation: free the slot or this source never validates again
            if let Ok(mut flying) = self.validating.lock() {
                flying.remove(src);
            }
        }
    }

    /// Collect the "changed" verdicts: drop entries still carrying that exact stamp (a
    /// mismatch means the entry was already replaced, and a late verdict must not kill the
    /// fresh one), forget the thumbnails likewise. When the user is looking at this file
    /// and has no unsaved work, borrow the reload machinery to swap in the new decode on
    /// the spot (the view survives when the size does); otherwise just re-arm the preload
    /// and flipping there naturally picks up the fresh decode. With unsaved work on screen
    /// the picture stays untouched — the entry is gone, sorting it out happens after saving.
    pub(super) fn finish_validated(&mut self) {
        let changed: Vec<(Source, Stamp)> = match self.validation_results.lock() {
            Ok(mut guard) => std::mem::take(&mut *guard),
            Err(_) => Vec::new(),
        };
        for (src, stamp) in changed {
            if !self.cache.remove_if(&src, &stamp) {
                continue;
            }
            self.thumbs.forget(src.document());
            let on_it = self
                .list
                .current()
                .is_some_and(|cur| cur.document() == src.document());
            if on_it && !self.has_unsaved() {
                self.represent_changed(src.document());
            } else {
                self.preload();
            }
        }
    }

    /// The file changed while the user is looking at it: borrow the reload machinery to
    /// re-decode on the spot (the view survives when the size does). The difference from
    /// `reload_now` is only leaving the list alone — same file, same folder.
    fn represent_changed(&mut self, file: &Source) {
        let page = self
            .shown_page()
            .filter(|shown| shown.document() == file)
            .map_or(0, |shown| shown.page_index());
        self.keep_view = self.kept_view(file);
        if page == 0 {
            self.show_current();
        } else {
            self.show_page(file, page);
        }
    }
}
