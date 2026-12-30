//! Whole-pin snapshot undo stack for image-level transforms (rotate / flip)
//! while preserving each pin's non-destructive `AnnotationScene`.

use std::collections::VecDeque;
use std::sync::Arc;

use pikna_raster::Bitmap;

use crate::annotate::AnnotationScene;

/// Maximum undo depth per pin window.
const UNDO_DEPTH: usize = 16;
/// Memory cap for stored base bitmap snapshots (128 MiB).
const UNDO_BYTES: usize = 128 * 1024 * 1024;

/// One undoable pin state pairing the clean base image with its live annotation scene.
#[derive(Clone, Debug)]
pub struct PinSnapshot {
    pub clean_base: Arc<Bitmap>,
    pub scene: AnnotationScene,
}

fn bytes_of(snap: &PinSnapshot) -> usize {
    snap.clean_base
        .w
        .saturating_mul(snap.clean_base.h)
        .saturating_mul(4)
}

/// Undo/redo stack for whole-pin rotate/flip transforms.
pub struct Undo {
    past: VecDeque<PinSnapshot>,
    future: Vec<PinSnapshot>,
    bytes: usize,
}

impl Undo {
    pub fn new() -> Self {
        Self {
            past: VecDeque::new(),
            future: Vec::new(),
            bytes: 0,
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    pub fn push(&mut self, before: PinSnapshot) {
        self.future.clear();
        self.bytes += bytes_of(&before);
        self.past.push_back(before);
        while self.past.len() > 1 && (self.past.len() > UNDO_DEPTH || self.bytes > UNDO_BYTES) {
            if let Some(old) = self.past.pop_front() {
                self.bytes -= bytes_of(&old);
            }
        }
    }

    pub fn undo(&mut self, now: PinSnapshot) -> Option<PinSnapshot> {
        let before = self.past.pop_back()?;
        self.bytes -= bytes_of(&before);
        self.future.push(now);
        Some(before)
    }

    pub fn redo(&mut self, now: PinSnapshot) -> Option<PinSnapshot> {
        let after = self.future.pop()?;
        self.bytes += bytes_of(&now);
        self.past.push_back(now);
        Some(after)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(w: usize, h: usize) -> PinSnapshot {
        PinSnapshot {
            clean_base: Arc::new(Bitmap::from_argb(w, h, vec![0xFF00_0000; w * h], true)),
            scene: AnnotationScene::empty((w, h)),
        }
    }

    #[test]
    fn undo_restores_snapshots_in_reverse_order() {
        let mut undo = Undo::new();
        let v0 = snap(2, 2);
        let v1 = snap(4, 4);
        undo.push(v0);
        let back = undo.undo(v1).expect("undoable");
        assert_eq!(back.clean_base.w, 2);
        assert!(!undo.can_undo());
        let fwd = undo.redo(back).expect("redoable");
        assert_eq!(fwd.clean_base.w, 4);
        assert!(!undo.can_redo());
    }

    #[test]
    fn new_change_clears_redo_side() {
        let mut undo = Undo::new();
        undo.push(snap(2, 2));
        undo.undo(snap(4, 4));
        assert!(undo.can_redo());
        undo.push(snap(6, 6));
        assert!(!undo.can_redo());
    }

    #[test]
    fn depth_cap_drops_oldest() {
        let mut undo = Undo::new();
        for i in 1..=20usize {
            undo.push(snap(i, 1));
        }
        let mut cur = snap(99, 1);
        let mut widths = Vec::new();
        while let Some(back) = undo.undo(cur) {
            widths.push(back.clean_base.w);
            cur = snap(0, 0);
        }
        assert_eq!(widths.len(), UNDO_DEPTH);
        assert_eq!(*widths.last().unwrap(), 5);
    }

    #[test]
    fn undo_nothing_when_empty() {
        let mut undo = Undo::new();
        assert!(undo.undo(snap(2, 2)).is_none());
        assert!(undo.redo(snap(2, 2)).is_none());
    }
}
