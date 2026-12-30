//! Installed and user-supplied fonts.
use crate::Result;
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub struct FontInfo {
    pub family: String,
    /// Available weights, 100..=900, sorted.
    pub weights: Vec<u16>,
}

/// Every usable family (no dot-prefixed system ones), sorted by name. Cached after the first call.
pub fn families() -> Vec<FontInfo> {
    todo!("analysis agent")
}

/// Registers a .ttf/.otf/.ttc for this process and returns its family name. Registering the same
/// file again is fine.
pub fn register_font(path: &Path) -> Result<String> {
    let _ = path;
    todo!("analysis agent")
}
