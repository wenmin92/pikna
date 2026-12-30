//! Window-system-agnostic, i18n-agnostic CPU UI component library.
//!
//! All widgets paint into an opaque `0xAARRGGBB` pixel buffer via [`canvas::Canvas`]
//! using semantic colors from [`theme::Theme`] (including [`theme::CompactTheme`]
//! for flush toolbars and floating popovers) and `em`-scaled layout metrics.

pub mod a11y;
pub mod canvas;
pub mod color;
pub mod form;
pub mod hints;
pub mod icons;
pub mod menu;
pub mod modal;
pub mod overlay;
pub mod popover;
pub mod status;
pub mod text;
pub mod theme;

pub use form::layout::Rect;
