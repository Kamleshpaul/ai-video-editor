//! Genshorts's editing model: the project document, every edit that can be made to it, undo history,
//! captions derived from transcripts, and style packs.
//!
//! This crate is pure data and logic (no Apple frameworks, no UI, no I/O beyond load/save), so
//! every behaviour is unit-testable. The UI, the agent bridge and the CLI all change a project
//! the same way: by applying [`EditCommand`]s through a [`History`].
#![forbid(unsafe_code)]

pub mod captions;
pub mod check;
pub mod edit;
pub mod history;
pub mod layout;
pub mod model;
pub mod my_style;
pub mod style;

pub use captions::*;
pub use check::*;
pub use edit::*;
pub use history::*;
pub use layout::*;
pub use model::*;
pub use my_style::*;
pub use style::*;
