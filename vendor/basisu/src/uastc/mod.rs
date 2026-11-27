//! UASTC LDR: unpack a 128-bit UASTC block into pixels.
//!
//! The pieces stack as mode property tables (`tables`), partition and BISE
//! tables, and the block unpack (`unpack`). This module holds the mode-count and
//! solid-color-mode constants shared across them.

pub mod bise;
pub mod huff_modes;
pub mod partitions;
pub mod patterns;
pub mod tables;
pub mod unpack;

/// Total UASTC block modes.
pub const TOTAL_UASTC_MODES: usize = 19;
/// The mode index reserved for solid-color blocks.
pub const UASTC_MODE_INDEX_SOLID_COLOR: u32 = 8;
