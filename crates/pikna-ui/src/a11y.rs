//! Shared accessibility tree wrapper types for custom-drawn UI builders.

/// Built accessibility tree update paired with reverse action lookup.
#[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
pub struct BuiltTree<A> {
    pub update: accesskit::TreeUpdate,
    /// Reverse lookup for action requests, keyed by the node AND the accesskit
    /// action type — one node can offer several (focus, click, value setting).
    pub actions: Vec<(accesskit::NodeId, accesskit::Action, A)>,
}

/// Rect helper shared by tree builders: window coordinates (physical pixels)
/// into `accesskit::Rect`.
#[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
pub fn a11y_rect(x: i32, y: i32, w: i32, h: i32) -> accesskit::Rect {
    accesskit::Rect {
        x0: x as f64,
        y0: y as f64,
        x1: (x + w) as f64,
        y1: (y + h) as f64,
    }
}
